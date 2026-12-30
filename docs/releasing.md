# Releasing

1. Set the version in `crates/app/Cargo.toml`, and build once so that `Cargo.lock` has it too.
2. Push a tag: `git tag v0.1.2 && git push origin v0.1.2`. GitHub Actions makes the installers, puts the web version online, and
   drafts a [release](https://github.com/trolleyman/pdfrond/releases) that lists the commits since the last one. If a part fails, there is
   no draft: `gh run rerun <run> --failed` tries only that part again.
3. Replace that list with a summary of what changed for users, in your own words, and publish it:
   `gh release edit v0.1.2 --notes-file notes.md --draft=false`

What a release has:

| System | Files |
| --- | --- |
| Linux | `.deb`, and `.tar.gz` for others and for mise |
| Windows | `-setup.exe`, and `-portable.zip`, which keeps its settings beside itself |
| macOS | a `.dmg` for each kind of processor |
| Web | GitHub Pages, which trolleyman.org shows at `/pdfrond/`. It goes online with the tag, before the release is published. |

`SHA256SUMS` has the checksums. GitHub also signs that its workflow made the files from that commit:

    gh attestation verify <file> --repo trolleyman/pdfrond

The installers are not signed for Windows and macOS yet, see [PLAN.md](../PLAN.md).

## Good to know

- GitHub often has no Mac with Apple's own processor free, and gives up after a while. An Intel one then makes that installer too.
- When dependencies change, run `python3 scripts/licences.py`, which writes the licences that the About panel shows.
