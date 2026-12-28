#!/usr/bin/env python3
"""Makes THIRD-PARTY-LICENSES.txt, which goes into every download: the licenses of the fonts, icons and libraries
built into Cinder's programs, for Linux and Windows together.

    python3 tools/licenses.py

Run it after any change to Cargo.lock or to the features in Cargo.toml, and commit the result; CI checks that it's up
to date. The texts come from the crates themselves, in cargo's registry folder.
"""
import glob, os, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
REGISTRY = pathlib.Path(os.environ.get("CARGO_HOME") or pathlib.Path.home() / ".cargo") / "registry/src"
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"]

# what AccessKit took from Chromium; its crates name this file but don't include it
CHROMIUM = """Copyright 2015 The Chromium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


# the notice for PawnIO's modules; the license's own text follows it
PAWNIO = """The Windows version of Cinder contains three modules of PawnIO.Modules, by namazso and contributors:
IntelMSR, AMDFamily17 and LpcIO, from release 0.2.12, exactly as that release has them (they are signed, and the
PawnIO driver runs no others). They are under the GNU Lesser General Public License, version 2.1 or (at your option)
any later version, which follows. Their source code is at https://github.com/namazso/PawnIO.Modules/tree/0.2.12 and
the release itself at https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12

Cinder's Windows hardware service hands these modules to the PawnIO driver, which runs them; Cinder's own code is
not linked with them. The PawnIO driver is not part of Cinder: you install it yourself, from https://pawnio.eu/"""


def read(path):
    text = pathlib.Path(path).read_text(encoding="utf-8", errors="replace")
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def squeezed(text):
    return " ".join(text.split())


def mit(holder):
    """The MIT text from Cinder's own LICENSE, with another copyright line."""
    return re.sub(r"(?m)^Copyright .*$", f"Copyright (c) {holder}", read(ROOT / "LICENSE"))


def crates():
    """(name, version, license, folder) of every library in the programs: no build tools, macros or test tools."""
    out = subprocess.run(
        ["cargo", "tree", "--locked", "-e", "no-dev,no-build,no-proc-macro", "--prefix", "none", "--no-dedupe", "-f", "{p}|{l}"]
        + [a for t in TARGETS for a in ("--target", t)],
        cwd=ROOT, env={**os.environ, "CARGO_TERM_COLOR": "never"}, stdout=subprocess.PIPE, text=True, check=True).stdout
    for row in sorted({r for r in out.splitlines() if r}):
        package, license = row.split("|")
        name, version = package.split()[0], package.split()[1].lstrip("v")
        if name == "cinder":
            continue
        folder = glob.glob(f"{glob.escape(str(REGISTRY))}/*/{name}-{version}")
        if not folder:
            sys.exit(f"{name} {version} isn't in {REGISTRY}")
        yield name, version, license, pathlib.Path(folder[0])


def needed(license, text):
    """Of the licenses a crate lets its users choose from, the long ones aren't needed beside a short one."""
    head = squeezed(text)[:300].lower()
    if " OR " not in license and "/" not in license:
        return True
    return "gnu general public" not in head and not ("apache license" in head and re.search("MIT|BSD|Zlib", license))


def main():
    every = list(crates())
    by_name = {name: folder for name, _, _, folder in every}
    whole = {}  # one crate's file for each license, for the crates that come without one
    for _, _, license, folder in every:
        files = [f for f in sorted(folder.glob("LICENSE*")) if f.is_file()]
        if len(files) == 1:
            whole.setdefault(license, read(files[0]))

    found = {}  # squeezed text -> (text, what it covers)
    def add(text, what):
        found.setdefault(squeezed(text).lower(), (text, []))[1].append(what)

    fonts = by_name["epaint_default_fonts"] / "fonts"
    add(read(ROOT / "assets/fonts/Geist-LICENSE.txt"), "Geist (font)")
    add("Copyright 2011 Canonical Ltd.\n\n" + read(fonts / "UFL.txt"), "Ubuntu Light (font)")
    add(read(fonts / "Hack-Regular.txt"), "Hack (font)")
    add(read(fonts / "emoji-icon-font-mit-license.txt"), "emoji-icon-font (icons)")
    if "monochrome_emoji_fonts" in read(ROOT / "Cargo.toml"):
        add("Copyright 2013 Google Inc. All Rights Reserved.\n\n" + read(fonts / "OFL.txt"), "Noto Emoji (font)")
    add(mit("2020-2021 Phosphor Icons"), "Phosphor (icons)")
    add(mit("The Rust Project contributors (https://github.com/rust-lang/rust/blob/main/COPYRIGHT)"), "The Rust standard library")
    # PawnIO's signed modules, built into cinder.exe as they are (packaging/windows/pawnio-modules.ps1 fetches them)
    add(PAWNIO + "\n\n" + read(ROOT / "assets/pawnio/LGPL-2.1.txt"),
        "PawnIO modules IntelMSR, AMDFamily17 and LpcIO 0.2.12 (LGPL-2.1-or-later), https://github.com/namazso/PawnIO.Modules/tree/0.2.12")

    for name, version, license, folder in every:
        what = f"{name} {version} ({license}), https://crates.io/crates/{name}/{version}"
        files = [f for f in sorted(folder.iterdir()) if re.match(r"(?i)(un)?licen[sc]e|copying|copyright|notice", f.name) and f.suffix != ".spdx"]
        texts = [t for t in map(read, files) if needed(license, t)]
        if not texts:
            authors = re.search(r"(?s)^authors = \[(.*?)\]", read(folder / "Cargo.toml"), re.M)
            names = [re.sub(r"\s*<.*?>", "", a) for a in re.findall(r'"(.*?)"', authors[1])] if authors else []
            holder = ", ".join(names) or f"the authors of {name}"
            if "MIT" in license:
                texts = [mit(holder)]
            elif license in whole:
                texts, what = [whole[license]], f"{what}, by {holder}"
            else:
                sys.exit(f"{name} {version} ({license}) comes without a license text: add one here")
        if name.startswith("accesskit"):
            texts.append(CHROMIUM)
        for t in texts:
            add(t, what)

    line = "-" * 100
    out = ["Third-party software in Cinder", "",
           "Cinder is under the MIT License. The fonts, icons and libraries below are built into its programs, each under its own",
           "license; some are only in the Linux version and some only in the Windows version. The source code of each library is at",
           "the address beside its name."]
    for text, covers in found.values():
        out += ["", line, *covers, line, "", text]
    (ROOT / "THIRD-PARTY-LICENSES.txt").write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
    print(f"THIRD-PARTY-LICENSES.txt: {len(every)} libraries, {len(found)} license texts")


main()
