#!/usr/bin/env bash
# Has VirusTotal scan an installer and adds the link to the notes of its release.
# tools/virustotal.sh <installer> <tag>     needs VT_API_KEY, and gh signed in
set -euo pipefail
file=$1 tag=$2
hash=$(sha256sum < "$file" | cut -c1-64)
link="https://www.virustotal.com/gui/file/$hash"
curl -sSf -o /dev/null -H "x-apikey: $VT_API_KEY" -F "file=@$file" https://www.virustotal.com/api/v3/files
notes=$(gh release view "$tag" --json body --jq .body)
if [[ $notes != *"$link"* ]]; then
  gh release edit "$tag" --notes "$notes"$'\n\n'"**Check it yourself:** [scan on VirusTotal]($link)"
fi
echo "$link"
