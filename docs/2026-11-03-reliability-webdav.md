# Reliability and sync follow-up

This round completes the remaining probe TCP/UDP allocation path, removes guesses based on subscription group names, adds manual subscription refresh previews, and makes release publication depend on native tray validation.

## WebDAV

- The form has a connection test for unsaved settings. It checks authentication and directory/file write, read, and delete access using a unique temporary file. It does not save credentials or upload configuration. Cleanup errors identify the temporary filename.
- Login and configuration encryption passwords have separate saved/missing states. A configured sync destination requires the necessary credentials before saving succeeds. Empty fields preserve saved passwords; failed saves preserve drafts. Changing server origin or account requires re-entering the login password.
- Native credential writes are verified through a fresh entry. Settings-write failure restores the previous credentials and preferences. Existing credential service/key names remain compatible.
- A Windows-only test writes both passwords to a random, isolated service namespace and reads them in a new process, then cleans them up. This does not access the user's application credentials.
- The reported Windows password-loss cause is not conclusively reproduced. Missing encryption passwords and native credential read/write failures are now distinguishable, and a successful save verifies persistence.

## DNS, subscriptions and diagnostics

DNS testing sends real DNS queries for `example.com`, validates transaction/question/answer records, and reports results and duration for each bootstrap and HTTPS upstream. HTTPS upstream hostnames are resolved using the selected bootstrap servers. Requests bypass explicit HTTP proxies; an active system TUN can still affect the path. Testing does not save preferences.

Manual subscription refresh stages the actual downloaded candidate and presents node additions, removals, parameter changes and rule counts. Confirmation applies that exact candidate without downloading again. A changed baseline or five-minute expiration requires a new preview. Background scheduled refresh remains automatic. Skipped and duplicate rules include individual explanations, bounded to the first 200 entries. Only built-in `DIRECT`, `REJECT`, and `REJECT-DROP` names retain those targets; custom groups follow the default exit.

Diagnostics now support source, level and text filters and chronological ordering. Exported JSON uses a strict field allowlist and categorized event timestamps. Original log text, endpoints, node names, subscription links, configuration and credentials are excluded, so the exported report intentionally has less detail than the local log viewer.

## Native tray and release

The release workflow calls the native interaction workflow and waits for it together with all installers. Artifact download only includes the three installer artifact names. The native observer releases backend locks before native window/menu calls and records its last observation stage. Native automation repeatedly switches between automatic and regional exits to exercise the previously intermittent Windows timeout. That historical timeout's root cause remains unconfirmed; a passing rerun alone is not evidence of a definitive fix.

## Local validation

- `cargo test --workspace --locked --offline -- --include-ignored`: 205 tests passed (195 app, 5 helper, 5 runtime) on macOS ARM64.
- `npm run build`: passed.
- `cargo build -p pinroute --locked --offline --features tray-smoke`: passed.
- Browser regression covers production React with Rust methods for draft WebDAV connection testing, cleanup, missing-encryption-password recovery, save-then-sync, DNS draft testing, subscription preview/apply, rule explanations and diagnostic filtering.
- Windows native credential persistence and Windows/Linux tray interaction are validated by the GitHub native workflow; results are recorded in the associated run.
