# Signing releases

Two separate signatures. The first one protects updates, the second one is what Windows looks at.

| | Release key (minisign) | Windows code signing (SignPath) |
|---|---|---|
| Signs | The checksum list `SHA256SUMS.txt`, and so every file of a release | `cinder.exe`, the uninstaller and the setup program |
| Checked by | Cinder, before it installs an update (since Beta 0.21.3) | Windows, in its download warning and permission prompts |
| Who can sign | The owner, on their own computer, with the key's password | SignPath, after the owner approves each request |
| State | The public key is in `src/update.rs` (`KEY`) since Beta 0.21.3 | Prepared; needs SignPath to accept the project |

## The release key

### Making it, once

On the owner's own computer, never on GitHub or a server:

```sh
brew install minisign
mkdir -p ~/.minisign
minisign -G -p ~/.minisign/cinder.pub -s ~/.minisign/cinder.key
```

minisign asks for a password; choose a long one and keep it in a password manager. The second line of
`~/.minisign/cinder.pub` is the public key: it goes into `KEY` in `src/update.rs`, and anybody may see it.

Cinder's key was made with minisign 2 and is of its new kind (SLH-DSA, starts with `U0w`). Signing and checking by hand need
minisign 2 or newer; older ones, which many Linux distributions still have, can't read it. Cinder itself can.

**Keep two copies of `cinder.key`** in different places, for example the password manager and a USB stick in a drawer.
Without the key and its password no copy of Cinder can update itself any more: everybody would have to install the next
version by hand, once. **Never put `cinder.key` in this repository, in a GitHub secret or in a message.**

### Signing a release

CI makes the draft. Before it is published, on a computer with minisign, the GitHub CLI signed in as the owner (`brew install gh`,
`gh auth login`) and the release's tag in this clone (`git fetch --tags`):

```sh
tools/sign_release.sh v0.21.3
```

It downloads the draft's files, checks them against `SHA256SUMS.txt`, shows that list, signs it, checks the signature
with the public key of that version's source, and adds `CHECKSUMS.minisig` to the draft. A release published without it
is shown by Cinder's update check, but not installed.

What this proves: the owner signed exactly these files. It doesn't prove what is in them. Compare the list with the
"Checksums" step of the CI run of that tag before you type the password.

The file isn't called `SHA256SUMS.txt.minisig`, minisign's own choice, because Beta 0.20.0 to 0.21.2 would take a file with
that name for the checksum list.

### Checking a download by hand

```sh
minisign -V -P U0w0bkaP3CaQEmfiyVwhzNKibO9Yon0DWXlLDGvBCr/WTkWNAfqQGdjL -m SHA256SUMS.txt -x CHECKSUMS.minisig
sha256sum -c --ignore-missing SHA256SUMS.txt
```

### If the key is lost or stolen

Make a new one and put its public half into `KEY`. If you still have the old key, sign that one release with it, since
that is what installed copies check:

```sh
CINDER_KEY=<old key file> CINDER_PUB=<old public key> tools/sign_release.sh v0.23.0
```

Copies that update to it trust the new key from then on. A copy that misses that release refuses the later ones and has to be
updated by hand once. Without the old key, say on the release page that this version has to be
installed by hand. If the key was stolen, change the GitHub password too: an attacker needs both.

## Windows code signing with SignPath

[SignPath Foundation](https://signpath.org) signs open-source projects for free. Windows then shows "SignPath Foundation" as
the publisher. A new certificate doesn't end the "Windows protected your PC" warning at once: that also depends on how
many people have downloaded the files.

### Applying, once (the owner)

1. Turn on two-step sign-in for GitHub, and later for SignPath: they require both.
2. Apply on https://signpath.org/apply with the repository's address. Their rules are on https://signpath.org/terms. They want
   the code signing policy linked from the download pages too: add it to the Downloads section of the next release's
   notes. Ask them whether their privacy rule (shown during installation, with a way to turn it off) covers the Epic
   Games covers, which Cinder on Windows downloads by itself until that is switched off.
   They decide; a young project with few users can be turned down, and can apply again later.
3. After they accept, in SignPath: a project with the slug `cinder`, connected to this repository; a signing policy
   `release-signing` with the owner as approver; and two artifact configurations, `programs` and `setup`, from
   [packaging/windows/signpath](../packaging/windows/signpath).
4. On GitHub, under Settings → Secrets and variables → Actions: the secret `SIGNPATH_API_TOKEN` (a token of a SignPath
   user who may only submit) and the variable `SIGNPATH_ORGANIZATION_ID`. The variable switches signing on.
5. Before the first signed tag, change every text that says the files aren't code-signed: README.md (Download and Code
   signing policy), docs/user-guide.md, packaging/windows/README.txt (it goes into the portable zip), TESTING.md, SUPPORT_MATRIX.md,
   RELEASE_PLAN.md and docs/windows-driver (install.md, limits.md, signing.md).

### At each release

The `windows` job stops twice and waits up to two and a half hours each time for the owner to approve a request on
signpath.io: first `cinder.exe` with the uninstaller, then the setup program made from them. It fails if a file comes back
unsigned. Checksums are made after that, so `tools/sign_release.sh` covers the signed files.

Not tried yet: SignPath itself. The rest was run with a certificate made for the test. Inno Setup pads the product details of
the setup program and the uninstaller with spaces; if SignPath refuses them for that, ask how to match them. Don't take the
restrictions out: their terms require them.
