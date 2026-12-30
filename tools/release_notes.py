#!/usr/bin/env python3
"""The text of a GitHub release: docs/release-notes/<version>.md, in the format docs/release-notes/README.md describes.

  release_notes.py changes            what changed since the last full release: read it before writing the notes
  release_notes.py check [--assets D] is the notes file of Cargo.toml's version in the format? With D, a folder with the
                                      built files, also: does Downloads name exactly those?
  release_notes.py title              the release's title
  release_notes.py self-test          checks of this script itself
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO = "https://github.com/Kryzillo/cinder"
WARNING = "⚠️ Experimental and beta features"
SECTIONS = [WARNING, "What's new", "Good to know", "Cinder supports", "Thank you", "Downloads"]
# Cinder's updater (src/update.rs, `plain`) shows the text without its Markdown and cuts it off after this many bytes
MOST = 12_000
# of SHA256SUMS.txt; the owner adds it to the draft (docs/release-signing.md), so the build never has it
SIGNATURE = "CHECKSUMS.minisig"


def version():
    return re.search(r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]


def title(v):
    return f"Cinder Beta {v}" if v.startswith("0.") else f"Cinder {v}"


def built(v):
    """The files the build makes, by the names the packaging scripts give them."""
    return {f"Cinder-{v}-{end}" for end in ("Setup-x64.exe", "windows-x64-portable.zip", "windows-x64.pdb", "linux-x86_64.tar.gz")} | {"SHA256SUMS.txt", SIGNATURE}


def problems(text, v, assets):
    """What is wrong with the notes, one sentence each; empty when nothing is."""
    out = []
    first, _, _ = text.partition("\n")
    if not re.fullmatch(rf"\*\*{re.escape(title(v))}: [^*]+[.!]\*\*", first):
        out.append(f"The first line has to be the bold summary: **{title(v)}: what the release brings.**")
    elif len(re.findall(r"[.!?](?=\s|\*)", first)) > 2:
        out.append("The summary is longer than two sentences.")
    heads = re.findall(r"^## (.*)$", text, re.M)
    if heads not in (SECTIONS, SECTIONS[1:]):
        out.append(f"The sections have to be, in this order: {'; '.join(SECTIONS)} (the first only when something is experimental). Found: {'; '.join(heads)}")
        return out
    parts = dict(zip(heads, re.split(r"^## .*$", text, flags=re.M)[1:]))
    out += [f"\"{h}\" is empty." for h, body in parts.items() if not body.strip()]
    topics = re.split(r"^### .*$", parts["What's new"], flags=re.M)
    if len(topics) < 2 or topics[0].strip():
        out.append("Everything under What's new belongs under a ### subheading.")
    if any(not t.strip() for t in topics[1:]):
        out.append("A subheading under What's new has nothing under it.")
    if re.search(r"^\|", text, re.M) or "<!--" in text:
        out.append("No tables and no comments: Cinder's updater shows them as they are typed.")
    if re.search("[\U0001F000-\U0001FAFF\u2600-\u27BF]", text.replace(f"## {WARNING}", "")):
        out.append("The only emoji is the warning sign in the experimental section's heading.")
    if re.search(r"\b(TODO|TBD|x\.xx\.x)\b", text):
        out.append("There is a placeholder left.")
    if hashes := [h for h in re.findall(r"\b[0-9a-f]{7,40}\b", text) if re.search("[a-f]", h) and re.search("[0-9]", h)]:
        out.append(f"No commit hashes: {', '.join(hashes)}")
    if (size := len(text.encode())) > MOST:
        out.append(f"{size} bytes: the updater cuts the text off after {MOST}.")
    named = set(re.findall(r"\[`([^`]+)`\]", parts["Downloads"]))
    if named != assets:
        out.append(f"Downloads doesn't name the release's files. Missing: {', '.join(sorted(assets - named)) or 'none'}. Not in the release: {', '.join(sorted(named - assets)) or 'none'}")
    for name in named:
        if f"[`{name}`]({REPO}/releases/download/v{v}/{name})" not in parts["Downloads"]:
            out.append(f"The link of {name} doesn't lead to this release's file.")
    return out


def changes():
    def run(*cmd):
        return subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()

    # full releases only: whoever updates from one gets everything the pre-releases after it brought as well
    v = version()
    tags = [t for t in run("git", "tag", "--merged", "HEAD", "--sort=-v:refname").splitlines() if re.fullmatch(r"v\d+\.\d+\.\d+", t) and t != f"v{v}"]
    last = tags[0]
    since = run("git", "log", "-1", "--format=%cI", last)
    print(f"# Changes from {last} to {v}\n\n## Commits\n{run('git', 'log', '--no-merges', '--format=- %s', f'{last}..HEAD')}")
    print("\n## Merged pull requests\n" + run("gh", "pr", "list", "--state", "merged", "--limit", "200", "--search", f"merged:>{since}", "--json", "number,title", "--jq", '.[] | "- \\(.number): \\(.title)"'))
    print(f"\n## Files\n{run('git', 'diff', '--stat=120', last, 'HEAD')}")
    log = (ROOT / "CHANGELOG.md").read_text()
    print(f"\n## Changelog\n{log[log.index('## Beta'):].split(f'## Beta {last[1:]}' + chr(10))[0]}")


def self_test():
    v = "0.99.0"
    files = "\n".join(f"- [`{n}`]({REPO}/releases/download/v{v}/{n})" for n in sorted(built(v)))
    good = f"**Cinder Beta {v}: Faster. And safer.**\n\n## {WARNING}\nA.\n\n## What's new\n\n### Health\nB.\n\n## Good to know\nC.\n\n## Cinder supports\nD.\n\n## Thank you\nE.\n\n## Downloads\n{files}\n"
    assert problems(good, v, built(v)) == [], problems(good, v, built(v))
    assert problems(good.replace(f"## {WARNING}\nA.\n\n", ""), v, built(v)) == []
    for old, new, says in [
        ("**Cinder Beta 0.99.0: ", "**Cinder Beta 0.98.0: ", "first line"), ("Faster. And safer.", "Faster. Safer. More.", "two sentences"),
        ("## Thank you", "## Thanks", "in this order"), ("\nD.", "", "\"Cinder supports\" is empty"), ("### Health\n", "", "subheading"), ("\nB.", "", "nothing under it"),
        ("C.", "| a | b |", "No tables"), ("C.", "C 🎉", "emoji"), ("C.", "C ⚠️", "emoji"), ("C.", "TBD", "placeholder"), ("C.", "See 187142d.", "hashes"), ("C.", "C" * MOST, "cuts the text off"),
        ("`Cinder-0.99.0-Setup-x64.exe`", "`Cinder-0.99.0-Setup-arm64.exe`", "Not in the release: Cinder-0.99.0-Setup-arm64.exe"), ("/v0.99.0/SHA", "/v0.98.0/SHA", "link of SHA256SUMS.txt"),
    ]:
        assert good.count(old) >= 1, old
        got = problems(good.replace(old, new, 1), v, built(v))
        assert any(says in p for p in got), (new, got)
    assert (title("0.21.0"), title("1.0.0")) == ("Cinder Beta 0.21.0", "Cinder 1.0.0")
    print("ok")


def main(args):
    if args == ["changes"]:
        changes()
    elif args == ["title"]:
        print(title(version()))
    elif args == ["self-test"]:
        self_test()
    elif args == ["check"] or (len(args) == 3 and args[:2] == ["check", "--assets"]):
        v = version()
        file = ROOT / "docs" / "release-notes" / f"{v}.md"
        name = file.relative_to(ROOT)
        if not file.exists():
            sys.exit(f"There are no release notes: write {name} (docs/release-notes/README.md says how)")
        assets = {p.name for p in pathlib.Path(args[2]).iterdir()} | {SIGNATURE} if len(args) == 3 else built(v)
        if found := problems(file.read_text(encoding="utf-8"), v, assets):
            sys.exit("\n".join([f"{name}:"] + [f"- {p}" for p in found]))
        print(f"{name} is in the format.")
    else:
        sys.exit(__doc__)


main(sys.argv[1:])
