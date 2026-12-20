# Code signing policy

Releases are not signed yet. We are asking the [SignPath Foundation](https://signpath.org)
to sign them for free, as it does for other open source projects.

- **What gets released:** only files that [GitHub Actions](../.github/workflows/release.yml)
  builds from the source code in this repository. No release is built on a
  private PC.
- **Who may change the code:** [reqonn](https://github.com/reqonn). Pull requests
  from others are reviewed before they are merged.
- **Who approves a release:** [reqonn](https://github.com/reqonn).
- **Privacy:** [what Rewind does and does not send](PRIVACY.md).

Each release has a SHA-256 checksum and a VirusTotal scan, so you can check that
your download is the published file.
