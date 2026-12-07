"""Fill fuzz/corpus/<target>/ with seeds from the files of the repository.

    python fuzz/seed.py                         netlists, records and edit ops
    python fuzz/seed.py --rnl PATH [--solver P] also solver inputs, and with rnl-solver their results

Run it from the root of the repository. The corpus is not committed (fuzz/.gitignore). A seed is
named by the hash of its content, so running it again adds nothing twice.
"""

import argparse
import hashlib
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPUS = ROOT / "fuzz" / "corpus"
# libFuzzer is run with -max_len=65536 (README.md); larger files would be cut.
MOST = 65536
SPICE = {".sp", ".cir", ".spice", ".inc", ".lib", ".l", ".net", ".ckt"}
SPECTRE = {".scs"}


def tracked():
    out = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True).stdout
    return [ROOT / p for p in out.decode("utf-8").split("\0") if p]


def put(target, data):
    if not data or len(data) > MOST:
        return False
    folder = CORPUS / target
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / hashlib.sha1(data).hexdigest()
    if path.exists():
        return False
    path.write_bytes(data)
    return True


def record_bodies(text):
    """The statements inside the braces of each RNL record of a netlist, comment marks removed."""
    lines = []
    for line in text.splitlines():
        stripped = line.lstrip()
        for mark in ("//", "*", ";"):
            if stripped.startswith(mark):
                lines.append(stripped[len(mark):].removeprefix(" "))
                break
        else:
            lines.append("")
    rnl = "\n".join(lines)
    bodies = []
    for start in re.finditer(r"@RNL\b(\([^)]*\))?\s*\{", rnl):
        depth, i, quote = 1, start.end(), None
        while i < len(rnl) and depth:
            c = rnl[i]
            if quote:
                if c == "\\":
                    i += 1
                elif c == quote:
                    quote = None
            elif c == '"':
                quote = c
            elif c == "{":
                depth += 1
            elif c == "}":
                depth -= 1
            i += 1
        if depth == 0:
            bodies.append(rnl[start.end():i - 1].strip("\n"))
    return bodies


def ops_of(text):
    """The ops written as `json!({"op": ...})` in a Rust test, each that is JSON as it stands."""
    found = []
    for m in re.finditer(r'json!\((\{"op".*?\})\)', text):
        try:
            found.append(json.loads(m.group(1)))
        except ValueError:
            pass
    return found


def solver_seeds(rnl, solver, netlists):
    """Solver inputs from `rnl problem --solver-input`, and with `solver` the results it gives
    for them."""
    added = 0
    for netlist in netlists:
        try:
            done = subprocess.run([rnl, "problem", "--solver-input", str(netlist)], capture_output=True, timeout=60)
        except subprocess.TimeoutExpired:
            continue
        if done.returncode != 0 or not done.stdout:
            continue
        added += put("solver_io", done.stdout)
        if solver:
            try:
                result = subprocess.run([solver, "solve", "-"], input=done.stdout, capture_output=True, timeout=120)
            except subprocess.TimeoutExpired:
                continue
            if result.stdout:
                # The target takes the input, a NUL byte and the result (fuzz_targets/solver_io.rs).
                added += put("solver_io", done.stdout + b"\0" + result.stdout)
    return added


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rnl", help="the rnl program, for solver inputs")
    parser.add_argument("--solver", help="the rnl-solver program, with --rnl, for solver results")
    args = parser.parse_args()
    counts = dict.fromkeys(["spice", "spectre", "records", "edit", "solver_io"], 0)
    netlists = []
    for path in tracked():
        suffix = path.suffix.lower()
        if suffix in SPICE | SPECTRE | {".rnl"}:
            data = path.read_bytes()
            target = "spectre" if suffix in SPECTRE else "spice"
            if suffix != ".rnl":
                counts[target] += put(target, data)
                if b"@RNL" in data and len(data) <= MOST:
                    netlists.append(path)
            for body in record_bodies(data.decode("utf-8", "replace")):
                counts["records"] += put("records", body.encode("utf-8"))
        elif suffix == ".rs" and ("rnl-edit" in path.parts or "rnl-cli" in path.parts):
            for op in ops_of(path.read_text(encoding="utf-8", errors="replace")):
                counts["edit"] += put("edit", json.dumps([op]).encode("utf-8"))
    if args.rnl:
        counts["solver_io"] += solver_seeds(args.rnl, args.solver, netlists[:40])
    for target, n in counts.items():
        print(f"{target}: {n} new seeds")


if __name__ == "__main__":
    main()
