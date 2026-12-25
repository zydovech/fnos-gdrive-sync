#!/usr/bin/env bash
# Optional NAS-side full .fpk auto-upgrade script for fnOS (root / cron).
# Keeps the main app running unprivileged (`run-as: package`) while allowing
# full package-level upgrades via `appcenter-cli install-fpk` (updates App Center version & manifest).
#
# Usage (example daily 04:00 cron on fnOS SSH):
#   0 4 * * * GITHUB_TOKEN="github_pat_xxx" /vol1/scripts/fnos-auto-update.sh >> /var/log/fngdrivesync-update.log 2>&1
#
# Optional environment variables:
#   GITHUB_REPO   default: zydovech/fnos-gdrive-sync
#   GITHUB_TOKEN  read-only Fine-grained PAT (Contents: Read) for private repos; empty for public repos
#   HTTPS_PROXY   optional proxy URL (e.g. http://127.0.0.1:7890) if NAS does not use TUN/side-router

set -euo pipefail

APPNAME="fngdrivesync"
GITHUB_REPO="${GITHUB_REPO:-zydovech/fnos-gdrive-sync}"
GITHUB_TOKEN="${GITHUB_TOKEN:-}"
MANIFEST_PATH="/var/apps/${APPNAME}/manifest"
API_URL="https://api.github.com/repos/${GITHUB_REPO}/releases/latest"

log() {
  echo "[$(date '+%Y-%m-%d %H:%M:%S')] $*"
}

if ! command -v appcenter-cli >/dev/null 2>&1; then
  log "ERROR: appcenter-cli not found; run this script on a fnOS host as root."
  exit 1
fi
if ! command -v jq >/dev/null 2>&1; then
  log "ERROR: jq is required (apt-get install -y jq)."
  exit 1
fi

CURRENT_VER="0.0.0"
if [ -f "$MANIFEST_PATH" ]; then
  CURRENT_VER="$(sed -n 's/^version=//p' "$MANIFEST_PATH" | tr -d '[:space:]')"
fi

CURL_AUTH=()
if [ -n "$GITHUB_TOKEN" ]; then
  CURL_AUTH=(-H "Authorization: Bearer ${GITHUB_TOKEN}")
fi

RELEASE_JSON="$(curl -fsSL \
  -H "Accept: application/vnd.github+json" \
  -H "X-GitHub-Api-Version: 2022-11-28" \
  -H "User-Agent: ${APPNAME}-updater" \
  "${CURL_AUTH[@]}" \
  "$API_URL")"

TAG_NAME="$(printf '%s' "$RELEASE_JSON" | jq -r '.tag_name // empty')"
LATEST_VER="${TAG_NAME#v}"
LATEST_VER="${LATEST_VER#V}"

if [ -z "$LATEST_VER" ]; then
  log "ERROR: failed to read tag_name from GitHub Release."
  exit 1
fi

if [ "$LATEST_VER" = "$CURRENT_VER" ] || [ "$(printf '%s\n%s\n' "$LATEST_VER" "$CURRENT_VER" | sort -V | tail -n 1)" = "$CURRENT_VER" ]; then
  log "Already up to date (installed=v${CURRENT_VER}, latest=v${LATEST_VER})."
  exit 0
fi

FPK_NAME="$(printf '%s' "$RELEASE_JSON" | jq -r '.assets[] | select(.name | endswith(".fpk")) | .name' | head -n 1)"
FPK_API_URL="$(printf '%s' "$RELEASE_JSON" | jq -r '.assets[] | select(.name | endswith(".fpk")) | .url' | head -n 1)"
FPK_DL_URL="$(printf '%s' "$RELEASE_JSON" | jq -r '.assets[] | select(.name | endswith(".fpk")) | .browser_download_url' | head -n 1)"
SUMS_API_URL="$(printf '%s' "$RELEASE_JSON" | jq -r '.assets[] | select(.name == "SHA256SUMS") | .url' | head -n 1)"
SUMS_DL_URL="$(printf '%s' "$RELEASE_JSON" | jq -r '.assets[] | select(.name == "SHA256SUMS") | .browser_download_url' | head -n 1)"

if [ -z "$FPK_NAME" ] || [ -z "$SUMS_API_URL" ]; then
  log "ERROR: Release v${LATEST_VER} is missing .fpk or SHA256SUMS asset."
  exit 1
fi

TMP_DIR="$(mktemp -d "/tmp/${APPNAME}-upgrade.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

download_asset() {
  local api_url="$1" dl_url="$2" out_file="$3"
  if [ -n "$GITHUB_TOKEN" ]; then
    # Use API endpoint for private repo asset; curl strips Authorization on cross-host redirect.
    curl -fsSL \
      -H "Accept: application/octet-stream" \
      -H "User-Agent: ${APPNAME}-updater" \
      "${CURL_AUTH[@]}" \
      -o "$out_file" \
      "$api_url"
  else
    curl -fsSL -H "User-Agent: ${APPNAME}-updater" -o "$out_file" "$dl_url"
  fi
}

log "New version detected: v${CURRENT_VER} -> v${LATEST_VER}. Downloading ${FPK_NAME}..."
download_asset "$SUMS_API_URL" "$SUMS_DL_URL" "${TMP_DIR}/SHA256SUMS"
download_asset "$FPK_API_URL" "$FPK_DL_URL" "${TMP_DIR}/${FPK_NAME}"

EXPECTED_SHA="$(awk -v f="$FPK_NAME" '$2 == f || $2 == ("*" f) {print tolower($1); exit}' "${TMP_DIR}/SHA256SUMS")"
ACTUAL_SHA="$(sha256sum "${TMP_DIR}/${FPK_NAME}" | awk '{print tolower($1)}')"

if [ -z "$EXPECTED_SHA" ] || [ "$EXPECTED_SHA" != "$ACTUAL_SHA" ]; then
  log "ERROR: SHA256 mismatch for ${FPK_NAME} (expected=${EXPECTED_SHA:-none}, actual=${ACTUAL_SHA})."
  exit 1
fi

log "SHA256 verified (${ACTUAL_SHA:0:12}...). Installing via appcenter-cli..."
appcenter-cli install-fpk "${TMP_DIR}/${FPK_NAME}"
log "Upgrade to v${LATEST_VER} completed successfully."
