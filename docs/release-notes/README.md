# Release notes

Every GitHub release of Cinder gets its title and text from a file here, `<version>.md`, named like the version in
`Cargo.toml`. When a `v*` tag is pushed, CI checks the file, compares its Downloads with the files it built, and makes
the draft release from it. A tag without the file, or with one that isn't in this format, makes no release.

Cinder's updater shows the same text under "What's new", without its Markdown and cut off after 12,000 bytes. So: no
tables, no comments, no pictures.

## The format

The title is made by CI: `Cinder Beta <version>`, nothing after it. The file starts with the summary:

```markdown
**Cinder Beta <version>: <the most important changes, in one or two sentences>.**

## ⚠️ Experimental and beta features

## What's new

### <Category>

## Good to know

## Cinder supports

## Thank you

## Downloads

- **Windows 10 and 11, 64-bit (x86-64), installer:** [`<file>`](<the release's address of it>). <How to install.>
```

1. **Experimental and beta features**: only when a feature is experimental, incomplete or beta. For each: what works,
   what is incomplete or unreliable, its hardware and software limits, and whether it is safe to try or better avoided
   on a PC used every day. It is about features: a whole release isn't called experimental because one of them is.
2. **What's new**: every meaningful addition, improvement and fix, under subheadings such as Hardware Monitoring, CPU
   and GPU Tuning, Health, Network, Storage, Interface and Usability, Bug Fixes. Only those the release needs. Short
   text that says what changed and why it matters, not one long bullet for every change.
3. **Good to know**: known bugs and limits, what hasn't run on real hardware, needed drivers and setup, what differs
   between hardware, what to do when updating. Only what the code, the tests or a report supports.
4. **Cinder supports**: systems, processors, graphics cards, motherboards and sensor chips, other software. Tell apart
   *supported and run on real hardware*, *supported, not run on real hardware*, *partly supported*, *experimental* and
   *not supported*. Being detected, or passing a simulated test, isn't support. Link to SUPPORT_MATRIX.md for the rest.
5. **Thank you**: a sentence or two for testers, contributors and people who report problems.
6. **Downloads**: every file of the release, with its system, architecture, format and how to install it.

Short, plain, US English, and useful to people who don't know the technical words. The warning sign in the experimental
heading is the only emoji. No commit hashes and nothing internal. Nothing said twice, and nothing left out to be short.

## Before a release

1. `python3 tools/release_notes.py changes` lists the commits, merged pull requests, changed files and changelog entries
   since the last **full** release. Its users see everything the pre-releases after it brought for the first time.
   (A pre-release's notes may cover only what is new since the one before, and say so.)
2. Look up every feature and fix in the code before it goes in the notes. Take out what isn't there.
3. Take what was tested from SUPPORT_MATRIX.md and TESTING.md, and keep real hardware, virtual machines and simulated
   tests apart.
4. Write the file, then run `python3 tools/release_notes.py check`.
5. Push, wait for CI, then push the tag. CI makes the draft.
6. Try the draft's own files and look at the page. The owner signs it with `tools/sign_release.sh v<version>`
   ([release-signing.md](../release-signing.md)); without that, Cinder won't install it. Then publish it. Afterwards open the page and every download link once.
7. If it is a full release, update README.md: the Latest update section, and the version, links and commands under Download.
   Change the version under the first picture only when the pictures are replaced.
