# GitHub App commit and push workflow

OtterTrove commits and GitHub operations use the installed GitHub App. The
repository entry point is `tools/github_app_git.py`.

## Identity and credentials

Before a commit, the entry point requires a readable GitHub App private key.
Set `GITHUB_APP_PRIVATE_KEY_PATH` to the PEM file, or provide the explicitly
configured `GITHUB_APP_PRIVATE_KEY_FILE` or `GITHUB_APP_PRIVATE_KEY` value. The
App ID and installation ID come from `GITHUB_APP_ID` and
`GITHUB_APP_INSTALLATION_ID`. A repository-local `.env` can provide missing
values and remains ignored by Git.

The entry point signs a short-lived App JWT, exchanges it for the installation
token, and uses that installation identity for GitHub API and Git operations.
When the App is available, both commit author and committer are
`ottertrove[bot]` with the `ottertrove[bot]@users.noreply.github.com` address.
The token is held in process memory and an invocation-only Git HTTP header. It
is never written to the repository or printed.

The workflow does not use GPG, SSH signing, 1Password, or another identity or
signing helper. Commit, tag, and push signing are disabled only on the Git
invocations started by this entry point. It supplies identity and signing
settings per subprocess and never changes global Git configuration. If the App
key or installation settings are unavailable, the command stops with an error
instead of falling back to a user identity.

## Commands

Run these commands from the repository root. `PyJWT` is required to sign the
App JWT.

```powershell
python tools/github_app_git.py validate
python tools/github_app_git.py commit --message "Describe the change"
python tools/github_app_git.py push
python tools/github_app_git.py publish --message "Describe the change"
```

`commit` stages the current tree and creates a commit with the App identity.
`push` checks `OtterTrove/OtterTrove`, creates it in the `OtterTrove`
organization when it is absent, sets `origin` to the HTTPS repository URL, and
pushes `main` with the installation token. Repository creation and push errors
are reported and do not trigger another identity or authentication method.

