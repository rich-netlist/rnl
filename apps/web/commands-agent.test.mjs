// What an agent may do with each command of the table (apps/viewer-ui/commands.json, `agent`): every command says it,
// so that a command added to a menu is not offered to agents, or kept from them, by chance. "run": as a person runs it;
// `{ "args": { name: type } }`: with these arguments in place of a dialog, a type "string", "number", "boolean", "path" or "any",
// with "?" when it may be left out; "person": only a person runs it. The table's `agent` list has the commands that only
// an agent runs, which no menu shows; their ids are none of the menus'.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const table = JSON.parse(readFileSync(new URL('../viewer-ui/commands.json', import.meta.url), 'utf8'));
const TYPES = new Set(['string', 'number', 'boolean', 'path', 'any']);

/** The commands of `items`, those of their submenus too. */
function* commandsIn(items) {
  for (const item of items) {
    if (typeof item === 'string') continue;
    if (item.items) yield* commandsIn(item.items);
    else yield item;
  }
}

const menuCommands = [...table.menus.flatMap((menu) => [...commandsIn(menu.items)]), ...table.shortcuts];

/** What is wrong with the `agent` field of `item`, or null. */
function problem(item) {
  const { agent } = item;
  if (agent === 'run' || agent === 'person') return null;
  if (agent === undefined) return 'has no agent field';
  if (agent === null || typeof agent !== 'object' || Object.keys(agent).join() !== 'args') return `has agent ${JSON.stringify(agent)}`;
  const args = Object.entries(agent.args ?? {});
  if (args.length === 0) return 'takes args, but names none';
  const wrong = args.find(([, type]) => typeof type !== 'string' || !TYPES.has(type.replace(/\?$/, '')));
  return wrong ? `has an argument ${wrong[0]} of type ${JSON.stringify(wrong[1])}` : null;
}

test('every command of the menus and the shortcuts says what an agent may do with it', () => {
  const wrong = menuCommands.map((item) => [item.id, problem(item)]).filter(([, p]) => p);
  assert.deepEqual(wrong, []);
});

test('every command has a label, which the agent API lists and the line of what an agent ran says', () => {
  const unnamed = [...menuCommands, ...table.agent].filter((item) => typeof item.label !== 'string' || item.label === '').map((item) => item.id);
  assert.deepEqual(unnamed, []);
});

test('a command that is in the table twice, for two platforms, says the same both times', () => {
  const seen = new Map();
  for (const item of menuCommands) {
    const said = JSON.stringify(item.agent);
    if (seen.has(item.id)) assert.equal(said, seen.get(item.id), item.id);
    seen.set(item.id, said);
  }
});

test('the commands that only an agent runs take arguments, have a label, and are no command of the menus', () => {
  const ids = new Set(menuCommands.map((item) => item.id));
  assert.ok(table.agent.length > 0);
  for (const item of table.agent) {
    assert.equal(problem(item), null, item.id);
    assert.ok(item.agent.args, `${item.id} takes arguments`);
    assert.equal(typeof item.label, 'string', item.id);
    assert.ok(!ids.has(item.id), `${item.id} is a command of the menus too`);
  }
});

test('the commands that ask a person for settings, or leave the page, are a person\'s', () => {
  const agentOf = new Map(menuCommands.map((item) => [item.id, item.agent]));
  for (const id of ['exit', 'about', 'check-updates', 'file-associations', 'solve-settings', 'grid-settings', 'new-window', 'save-comment-copy']) {
    assert.equal(agentOf.get(id), 'person', id);
  }
  for (const id of ['solve', 'toggle-usages', 'fit', 'reload', 'save']) assert.equal(agentOf.get(id), 'run', id);
});

test("library commands leave the interactive manifest chooser and network permission with the user", () => {
  const ids = new Set(table.agent.map(item => item.id));
  for (const id of ["library-load", "library-state", "library-remove", "set-redirect"]) assert.ok(ids.has(id));
  assert.equal(menuCommands.find(item => item.id === "load-manifest").agent, "person");
  const source = readFileSync(new URL("../viewer-ui/agent-api.js", import.meta.url), "utf8");
  assert.doesNotMatch(source.slice(source.indexOf("const SETTINGS"), source.indexOf("const AGENT_ONLY")), /"network-access"\s*:/);
});

test("offline hosts hide network access and agents cannot toggle it", () => {
  const toggle = menuCommands.find(item => item.id === "toggle-network-access");
  assert.equal(toggle.unless, "networkOffline");
  assert.equal(toggle.agent, "person");
});
