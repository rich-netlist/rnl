// Native macOS smoke for an installed .app copied out of its DMG. Uses WindowServer pixels
// and Apple's Vision OCR; DOM existence alone cannot pass. Run on a logged-in macOS runner.
import assert from 'node:assert/strict';
import {execFileSync, spawnSync} from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {fileURLToPath} from 'node:url';

assert.equal(process.platform,'darwin');
const app=path.resolve(process.argv[process.argv.indexOf('--app')+1]);
assert.ok(app.endsWith('.app') && fs.existsSync(app),'Pass --app PATH.app');
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'../../..');
const output=process.env.SMOKE_OUTPUT_DIR || fs.mkdtempSync(path.join(os.tmpdir(),'rnl-macos-smoke-'));
fs.mkdirSync(output,{recursive:true});
const sample=path.join(root,'tests/conformance/cases-0.4/from-0.2/04-hierarchy.sp');
const original=fs.readFileSync(sample);
const observer=path.join(output,'observe');
execFileSync('swiftc',[path.join(root,'apps/desktop/tests/macos-observe.swift'),'-o',observer]);
execFileSync('codesign',['--verify','--deep','--strict','--verbose=2',app],{stdio:'inherit'});
const signature=spawnSync('codesign',['-dvv',app],{encoding:'utf8'});
fs.writeFileSync(path.join(output,'signature.txt'),signature.stdout+signature.stderr);
assert.match(signature.stderr,/Signature=adhoc/,'The shipped bundle must be ad-hoc signed.');
// --packages with|without: the public packages are among the app's resources, which the viewer searches
// without a network (public_packages.rs), or the app has none
const packagesAt=process.argv.indexOf('--packages');
if(packagesAt>=0) {
  const mode=process.argv[packagesAt+1], folder=path.join(app,'Contents/Resources/public-packages');
  assert.ok(mode==='with'||mode==='without','--packages takes with or without.');
  if(mode==='without') assert.ok(!fs.existsSync(folder),'The app without the public packages has them.');
  else {
    // eda-style in the version the folder's lock file says
    assert.ok(fs.existsSync(path.join(folder,'public-packages.json')),'public-packages.json is not among the app\'s public packages.');
    const style=JSON.parse(fs.readFileSync(path.join(folder,'public-packages.json'),'utf8')).packages.find(p=>p.name==='eda-style');
    assert.ok(style,'eda-style is not in the lock file of the app\'s public packages.');
    for(const file of [`eda-style/${style.version}/eda-style.rnl`,'LICENSES/MIT.txt']) assert.ok(fs.existsSync(path.join(folder,file)),`${file} is not among the app's public packages.`);
  }
}
const osa=script=>execFileSync('osascript',['-e',script],{encoding:'utf8',timeout:15000});
const key=(key,modifiers='')=>osa(`tell application "System Events"
  set frontmost of (first application process whose bundle identifier is "io.github.rich-netlist.viewer") to true
  keystroke ${JSON.stringify(key)} ${modifiers}
end tell`);
const menu=(name,item)=>osa(`tell application "System Events" to tell (first application process whose bundle identifier is "io.github.rich-netlist.viewer")
  click menu item ${JSON.stringify(item)} of menu 1 of menu bar item ${JSON.stringify(name)} of menu bar 1
end tell`);
const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const appProcess='first application process whose bundle identifier is "io.github.rich-netlist.viewer"';
// Whether the app is the frontmost one, asked again after it was told to be: a menu clicked while another
// application still holds the menu bar has been seen to do nothing, with no error.
async function toFront() {
  const end=Date.now()+15000;
  for(;;) {
    osa(`tell application "System Events" to set frontmost of (${appProcess}) to true`);
    if(osa(`tell application "System Events" to get frontmost of (${appProcess})`).trim()==='true') return true;
    if(Date.now()>end) return false;
    await sleep(250);
  }
}
// One look at the window, as `observe` takes it, or null when it could not be taken.
function peek(label) {
  try { return JSON.parse(execFileSync(observer,[path.join(output,`${label}.png`)],{encoding:'utf8',timeout:20000})); } catch { return null; }
}
// Choose a menu item once the app is in front, and wait for what it shows (`check` of `observe`). A click that
// showed nothing is made once more, up to three times, unless the window already shows what `open` looks for: a box
// that is open, though Vision did not read it as `check` wants (it has read "RNLcore" for "RNL core"), would be
// opened a second time, and a second box is not closed by one Escape. Each try that failed keeps the window as it was
// seen (LABEL-try-N.png) and what the system said of the windows (LABEL-try-N.txt), which the workflow keeps as artifacts.
async function choose(name,item,label,check,open) {
  let last;
  for(let attempt=1;attempt<=3;attempt++) {
    const front=await toFront();
    const seen=attempt>1 && open ? peek(label) : null;
    if(seen && open(seen)) console.log(`${name} > ${item}: shown already, not chosen again`);
    else try { menu(name,item); } catch(error) { last=`${name} > ${item}: ${error}`; }
    try { return await observe(label,check,20); }
    catch(error) {
      last=String(error);
      const shot=path.join(output,`${label}.png`);
      if(fs.existsSync(shot)) fs.copyFileSync(shot,path.join(output,`${label}-try-${attempt}.png`));
      let said;
      try {
        said=osa(`tell application "System Events"
  set frontName to name of first application process whose frontmost is true
  set windowNames to name of every window of (${appProcess})
  return frontName & " | " & (windowNames as string)
end tell`);
      } catch(failure) { said=String(failure); }
      fs.writeFileSync(path.join(output,`${label}-try-${attempt}.txt`),`app in front before the click: ${front}\nfront application and windows after: ${said}\n${last}\n`);
      console.log(`${name} > ${item}: try ${attempt} showed nothing (app in front: ${front}); ${said.trim()}`);
    }
  }
  throw new Error(`${name} > ${item} showed no ${label} in three tries: ${last}`);
}
// Close a box with Escape, and go on only when the window is seen without it, at most three times: a box left open keeps
// the keys of the window, and the next step times out for it.
async function dismiss(label,gone) {
  for(let attempt=1;attempt<=3;attempt++) {
    osa('tell application "System Events" to key code 53');
    try { await observe(`${label}-closed`,gone,8); return; }
    catch(error) { console.log(`${label}: Escape ${attempt} left the box open`); }
  }
  throw new Error(`The ${label} box stayed open after three Escapes`);
}
async function observe(label,check,seconds=90) {
  const end=Date.now()+seconds*1000; let last;
  while(Date.now()<end) {
    try {
      const result=execFileSync(observer,[path.join(output,`${label}.png`)],{encoding:'utf8',timeout:20000});
      last=JSON.parse(result);
      fs.writeFileSync(path.join(output,`${label}.json`),JSON.stringify(last,null,2));
      if(check(last)) return last;
    } catch(error) { last=String(error); }
    await new Promise(resolve=>setTimeout(resolve,500));
  }
  throw new Error(`Timed out: ${label}: ${JSON.stringify(last)}`);
}
const text=r=>r.words.map(w=>w.text).join(' ');
// The About box: its versions line, as Vision reads it with or without the space ("RNL core", "RNLcore"), or its title with
// its Close button; and whether it is there at all, by its title.
const aboutShown=r=>/RNL\s*core/i.test(text(r)) || (/About RNL Viewer/.test(text(r)) && /\bClose\b/.test(text(r)));
const aboutOpen=r=>/About RNL Viewer/.test(text(r));
// Network Access consent dialog (offline by default) and Check for Updates result dialog.
const updatesOpen=r=>/Check for Updates/i.test(text(r));
const updatesShown=r=>updatesOpen(r) && /latest|newer|available|no release|could not/i.test(text(r));
const consentOpen=r=>!updatesOpen(r) && /Network Access/i.test(text(r));
const consentShown=r=>consentOpen(r) && /api\.github\.com/i.test(text(r)) && /Allow for this session/i.test(text(r));
const drawn=(r,left=0.38)=>{
  const labels=r.words.filter(w=>w.x>left), amps=labels.filter(w=>/\bam[il]?p\b/.test(w.text));
  // X1/X2 are only ~10 pixels high on the runner's 1024px desktop and Vision can omit them.
  // Two separated stage names plus a source/supply/third-instance label prove the schematic
  // independently of source text. Individual tiny labels can be omitted by Vision, and a grid dot
  // just above "amp" can be read into it as "amip" (Intel runner, 1200x800 at 107%).
  return r.circuitInk>200 && r.circuitDensity<0.35 && amps.length>=2 &&
    Math.max(...amps.map(w=>w.x))-Math.min(...amps.map(w=>w.x))>0.08 &&
    labels.some(w=>/\b(?:Vin|Vdd|X3)\b/i.test(w.text));
};

try {
  // This is the documented terminal workaround, applied to the installed bundle, not its build tree.
  execFileSync('xattr',['-w','com.apple.quarantine','0083;00000000;RNL CI;',app]);
  execFileSync('xattr',['-dr','com.apple.quarantine',app]);
  execFileSync('open',['-n','-a',app,sample]);
  await observe('finder-cold',r=>text(r).includes('04-hierarchy.sp') && drawn(r));
  osa('tell application "System Events" to tell (first application process whose bundle identifier is "io.github.rich-netlist.viewer") to set frontmost to true');
  const menus=osa('tell application "System Events" to tell (first application process whose bundle identifier is "io.github.rich-netlist.viewer") to get name of every menu bar item of menu bar 1');
  fs.writeFileSync(path.join(output,'menus.txt'),menus);
  await choose('RNL Viewer','About RNL Viewer','about',aboutShown,aboutOpen);
  await dismiss('about',r=>!aboutOpen(r) && drawn(r));
  // Cmd+B belongs to the native menu; physical Control+Q edits, leaving Cmd+Q to Quit.
  key('b','using command down');
  await observe('sidebar-hidden',r=>!r.words.some(w=>w.x<0.35 && /Netlist/.test(w.text)) && drawn(r,0.03));
  key('b','using command down');
  await observe('sidebar-restored',r=>r.words.some(w=>w.x<0.35 && /Netlist/.test(w.text)) && drawn(r));
  await choose('Help','Check for Updates...','network-consent',consentShown,consentOpen);
  await dismiss('network-consent',r=>!consentOpen(r) && drawn(r));
  await choose('Help','Check for Updates...','network-consent-grant',consentShown,consentOpen);
  let consentDismissed=false;
  for(let attempt=1;attempt<=3;attempt++) {
    let sendReturn=true;
    if(attempt>1) {
      const seen=peek('network-consent-granted');
      if(seen && !consentOpen(seen)) { consentDismissed=true; break; }
      sendReturn=Boolean(seen && consentOpen(seen));
    }
    if(sendReturn) {
      await toFront();
      osa('tell application "System Events" to key code 36');
    }
    try { await observe('network-consent-granted',r=>!consentOpen(r),5); consentDismissed=true; break; }
    catch { console.log(`network-consent: Return ${attempt} left the box open`); }
  }
  assert.ok(consentDismissed,'The Network Access consent dialog stayed open after three Returns');
  await observe('updates',updatesShown,30);
  await dismiss('updates',r=>!updatesOpen(r) && drawn(r));
  key('q','using control down');
  await observe('editing',r=>/Apply and Exit/.test(text(r)));
  key('a','using command down'); key('c','using command down');
  let copied='';
  const clipboardEnd=Date.now()+5000;
  while(Date.now()<clipboardEnd) {
    copied=execFileSync('pbpaste',{encoding:'utf8'});
    if(/Two-stage buffer/.test(copied)) break;
    await new Promise(resolve=>setTimeout(resolve,100));
  }
  fs.writeFileSync(path.join(output,'copied-source.txt'),copied);
  if(!/Two-stage buffer/.test(copied)) {
    fs.writeFileSync(path.join(output,'edit-menu.txt'),osa('tell application "System Events" to tell (first application process whose bundle identifier is "io.github.rich-netlist.viewer") to get name of every menu item of menu 1 of menu bar item "Edit" of menu bar 1'));
    execFileSync(observer,[path.join(output,'copy-failed.png')]);
  }
  assert.match(copied,/Two-stage buffer/,'Native Cmd+A/C must select/copy the source.');
  key('q','using control down');
  await observe('reading',drawn);
  // A second LaunchServices open reaches an already-running app, as Finder's Open With does.
  const next=path.join(root,'tests/conformance/equivalence-0.4/inverter-chain.scs');
  execFileSync('open',['-a',app,next]);
  await observe('finder-warm',r=>text(r).includes('inverter-chain.scs') && r.circuitInk>200 && r.circuitDensity<0.35);
  execFileSync('open',['-a',app,sample]);
  await observe('finder-return',drawn);
  osa('tell application "System Events" to tell appearance preferences to set dark mode to true');
  await observe('dark',r=>drawn(r) && r.footerBrightness<0.3);
  osa('tell application "System Events" to tell appearance preferences to set dark mode to false');
  await observe('light',r=>drawn(r) && r.footerBrightness>0.7);
  const settings=path.join(os.homedir(),'Library/Application Support/io.github.rich-netlist.viewer/settings.json');
  assert.ok(fs.existsSync(settings),'Settings must use the macOS application support directory.');
  fs.copyFileSync(settings,path.join(output,'settings.json'));
  assert.deepEqual(fs.readFileSync(sample),original,'Opening the sample must not write it.');
  key('q','using command down');
  const quitEnd=Date.now()+10000;
  while(Date.now()<quitEnd && spawnSync('pgrep',['-x','rnl-viewer']).status===0) {
    await new Promise(resolve=>setTimeout(resolve,100));
  }
  assert.equal(spawnSync('pgrep',['-x','rnl-viewer']).status,1,'Cmd+Q must exit before cleanup kills any process.');
  console.log('Packaged app: ad-hoc signature, cold/warm Finder opens, real schematic pixels/OCR, menus, Cmd/Control keys, settings and dark/light screenshots passed.');
} finally {
  spawnSync('pkill',['-x','rnl-viewer']);
  osa('tell application "System Events" to tell appearance preferences to set dark mode to false');
}
