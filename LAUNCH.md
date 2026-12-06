# Launch checklist — v1.0.0

Pending work for the v1.0 launch, in dependency order. Decisions already
made: VN-first launch, Developer ID signed/notarized macOS builds, winget + AUR as
new channels, metrics via GitHub Traffic + release downloads + report
relay issue volume.

Windows validation is intentionally deferred. The initial v1.0.0 release may
proceed without it, but Windows must not be described as validated until the
deferred Windows track below is complete.

## 1. Freeze the release candidate

- [ ] Commit and push the final release-candidate commit.
- [ ] Run the metadata audit and fix any failure:

      ./scripts/check-release-metadata.sh --pre-release 1.0.0

      Checksum placeholders are expected in pre-release mode because they can
      only be filled after the release assets exist.

- [ ] Confirm the final commit has a successful `verify.yml` run.

Non-Windows validation before the tag:

- [ ] Linux file dialogs: smoke native GNOME and KDE. Partial evidence:
      isolated headless Wayland rfd save/open/folder checks passed through
      `xdg-desktop-portal-gtk` on 2026-12-03; editor integration and KDE still
      need their own smoke tests.
- [x] Google Drive sharing: deferred for 1.0.0. No `QS_GDRIVE_CLIENT_ID` /
      `QS_GDRIVE_CLIENT_SECRET` exists in GitHub secrets and `release.yml` does not
      bake them in, so release builds have the Drive menu items disabled. The README
      and the website no longer mention Drive sharing. Re-add them after a Google
      Cloud OAuth client (Desktop app, `drive.file` scope) is created, wired into
      `release.yml`, and the connect/share/revoke/disconnect flow is validated.
- [x] Smart Move cursor behavior: cursor-level smoke passed on 2026-12-03 in an
      isolated Xvfb session. Hovering the recognized `General` line drew the
      accent proposal box; clicking it and then a destination moved the pixels
      and produced one selected object. Evidence:
      `~/.agents/outputs/quickshort/testresults/smart-move-cursor-2026-12-03/`.

## 2. Build the release artifacts

`release.yml` is manual; pushing a tag does not build the artifacts.

```bash
gh workflow run release.yml --ref main -f version=1.0.0 -f installer_preview=false
```

- [ ] Wait for the workflow to succeed on the exact final commit SHA.
- [ ] Confirm the metadata audit step passed in the `metadata` job.
- [ ] Download and inspect the macOS artifacts on a Mac:
      `codesign --verify --deep --strict`, Gatekeeper assessment and notarization
      staple check for the dmg.

## 3. Tag and publish

Tag the exact commit built in step 2:

```bash
git tag -a v1.0.0 -m "v1.0.0 — initial stable release"
git push origin v1.0.0
```

Then create the draft release from the successful build run:

```bash
gh workflow run publish-release.yml -f build_run_id=<release.yml-run-id>
```

`publish-release.yml` refuses to draft the release unless the tag points to the
tested build commit, a successful verify run exists for that SHA, all platform
assets and checksums are present, and every asset has an ed25519 signature.

- [ ] Inspect the generated draft release.
- [ ] Publish it and mark it **Latest**; keep v0.x as pre-releases.
- [ ] Confirm all macOS, Windows and Linux assets are attached.
- [ ] Confirm the Homebrew tap update ran or complete it manually if `TAP_TOKEN`
      is unavailable.

## 4. Fill real checksums and submit non-Windows packages

```bash
# AUR — sha256 of the deb
curl -sL https://github.com/2tsoftwareapp/quickshort/releases/download/v1.0.0/quickshort_amd64.deb | sha256sum
```

- [ ] `packaging/aur/PKGBUILD` → `sha256sums`, publish as
      `quickshort-bin` on aur.archlinux.org (needs an AUR account).

The strict metadata audit remains red until the deferred winget checksum is
filled; use it as the final packaging gate in the Windows track.

### Flatpak / Flathub

The manifest in this repository is packaging source for the external Flathub
repository. Its source pin cannot be made self-referential inside the same
commit, so update it in the Flathub repository after the final tag exists:

- [ ] Copy `packaging/flatpak/` into the Flathub repo checkout.
- [ ] Set the source `tag` to `v1.0.0` or the commit SHA of that tag.
- [ ] Validate the Flatpak build before opening or updating the Flathub PR.

## 5. WAF rate-limit rule (~5 min, independent)

Dashboard → zone `2tsoftware.app` → **Security → WAF → Rate limiting
rules → Create rule**:

- Expression:
  `http.host eq "share.2tsoftware.app" and http.request.uri.path eq "/u" and http.request.method eq "POST"`
- Characteristics: `IP`; Period: 60 s; Requests: 60
- Action: **Block**, timeout 10 minutes

(The 30-uploads/day KV quota in the worker stays the real limit; this
just absorbs request floods at the edge.)

## 6. Demo video

Done: the 52 s keynote film (English, 1080p, music and sound effects) is on
the landing page and linked from the README.

- Re-render: `cd appshot-video && npm run build:keynote` (4K:
  `build:keynote:4k`), then encode into `docs/assets/` — see
  `appshot-video/src/keynote/README.md`.
- Attach `appshot-video/out/Keynote-Markup.mp4` to the launch posts.

## 7. Launch posts (after release publication)

- [ ] WeCommit + J2TEAM + dev-VN groups — video attached
- [ ] Viblo long-form post (only if the video gets traction)

## 8. Measure (week after)

- GitHub repo → **Insights → Traffic** (visitors + referrers)
- `gh api repos/2tsoftwareapp/quickshort/releases` → `download_count` per asset
- Issue volume from the report relay (`user-report` / `user-request` labels)

## Deferred Windows track

Do not claim Windows validation until these are complete. Full step-by-step
script with evidence collection: `docs/UAT-WINDOWS.md`.

- [ ] `winget`-free install: run `Quickshort-Windows-Setup.exe` from
      Releases → SmartScreen **More info → Run anyway**
- [ ] hotkey → region capture → annotate → save
- [ ] album: thumb lands, right-click → **Share Link** → ↗ chip appears
- [ ] right-click again → **Revoke Link** → link returns 404 in browser
- [ ] OCR copy/find works with the selected Windows OCR language pack
- [ ] tray menu → Check for Updates works
- [ ] reboot/input-trap regression check passes
- [ ] decide whether production signing through SignPath is required
- [ ] compute the published installer SHA-256, fill
      `packaging/winget/quickshort.installer.yaml` → `InstallerSha256`, then
      submit through `wingetcreate` or a `microsoft/winget-pkgs` PR
- [ ] run the final packaging gate:

      ./scripts/check-release-metadata.sh --strict 1.0.0

## Done already (context)

- `share.2tsoftware.app` + `report.2tsoftware.app` custom domains live;
  share links are revocable (DELETE + delete-key, `shares.json` ledger,
  ↗ chip, Revoke Link menu, card Share→Revoke)
- report relay capped at 10 reports/IP/day
- `packaging/aur/`, `packaging/winget/` manifests committed
- MIT LICENSE
- CI: `verify.yml` runs the album demo under Xvfb (X11) and nested
  Weston (Wayland) every push; macOS verified locally
