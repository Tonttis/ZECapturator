# Code signing policy

Releases are not signed yet, so Windows may show a warning. We want to sign them
once the project is bigger.

- **What gets released:** only files that [GitHub Actions](../.github/workflows/release.yml)
  builds from the source code in this repository. No release is built on a
  private PC.
- **Who may change the code:** [reqonn](https://github.com/reqonn). Pull requests
  from others are reviewed before they are merged.
- **Who approves a release:** [reqonn](https://github.com/reqonn).
- **Privacy:** [what Rewarp does and does not send](PRIVACY.md).

Each release has a SHA-256 checksum and a VirusTotal scan, so you can check that
your download is the published file.
