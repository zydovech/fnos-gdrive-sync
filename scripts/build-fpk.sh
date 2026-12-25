#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TOOLS_DIR="${ROOT_DIR}/tools"
FPK_SRC="${ROOT_DIR}/fpk"
DIST_DIR="${ROOT_DIR}/dist"
STAGE_DIR="${ROOT_DIR}/target/fpk-stage"
TARGET="x86_64-unknown-linux-musl"
APPNAME="fngdrivesync"
VERSION="$(sed -n 's/^version=//p' "${FPK_SRC}/manifest" | tr -d '[:space:]')"

echo "==> [1/5] Generating icons..."
python3 "${ROOT_DIR}/scripts/generate-icons.py"

echo "==> [2/5] Building Rust static binary (${TARGET})..."
cd "${ROOT_DIR}"
CC_x86_64_unknown_linux_musl="${CC_x86_64_unknown_linux_musl:-musl-gcc}" \
  cargo build --release --target "${TARGET}"

BIN_BUILT="${ROOT_DIR}/target/${TARGET}/release/${APPNAME}"
if [ ! -x "${BIN_BUILT}" ]; then
  echo "ERROR: built binary not found at ${BIN_BUILT}" >&2
  exit 1
fi
file "${BIN_BUILT}" || true

echo "==> [3/5] Ensuring tools (rclone & fnpack)..."
if [ ! -x "${TOOLS_DIR}/rclone" ]; then
  echo "ERROR: missing ${TOOLS_DIR}/rclone (Linux amd64 binary)" >&2
  exit 1
fi
if [ ! -x "${TOOLS_DIR}/fnpack" ]; then
  echo "ERROR: missing ${TOOLS_DIR}/fnpack" >&2
  exit 1
fi

echo "==> [4/5] Preparing clean FPK staging directory..."
rm -rf "${STAGE_DIR}"
mkdir -p "${STAGE_DIR}" "${DIST_DIR}"
cp -a "${FPK_SRC}/." "${STAGE_DIR}/"
mkdir -p "${STAGE_DIR}/app/bin"
cp -f "${BIN_BUILT}" "${STAGE_DIR}/app/bin/${APPNAME}"
cp -f "${TOOLS_DIR}/rclone" "${STAGE_DIR}/app/bin/rclone"
chmod 755 "${STAGE_DIR}/app/bin/${APPNAME}" "${STAGE_DIR}/app/bin/rclone"
chmod 755 "${STAGE_DIR}/cmd/"*
find "${STAGE_DIR}" -name ".DS_Store" -delete

echo "==> [5/5] Packaging .fpk with official fnpack..."
cd "${DIST_DIR}"
rm -f "${DIST_DIR}/${APPNAME}.fpk" "${DIST_DIR}/${APPNAME}-${VERSION}-x86.fpk"
"${TOOLS_DIR}/fnpack" build --nosign --directory "${STAGE_DIR}"

if [ -f "${DIST_DIR}/${APPNAME}.fpk" ]; then
  mv -f "${DIST_DIR}/${APPNAME}.fpk" "${DIST_DIR}/${APPNAME}-${VERSION}-x86.fpk"
elif [ -f "${STAGE_DIR}/${APPNAME}.fpk" ]; then
  mv -f "${STAGE_DIR}/${APPNAME}.fpk" "${DIST_DIR}/${APPNAME}-${VERSION}-x86.fpk"
fi

OUT_FPK="${DIST_DIR}/${APPNAME}-${VERSION}-x86.fpk"
if [ ! -f "${OUT_FPK}" ]; then
  echo "ERROR: expected output ${OUT_FPK} not found" >&2
  ls -la "${DIST_DIR}" "${STAGE_DIR}"
  exit 1
fi

OUT_BIN="${DIST_DIR}/${APPNAME}-${VERSION}-linux-x86_64"
cp -f "${BIN_BUILT}" "${OUT_BIN}"
chmod 755 "${OUT_BIN}"

sha256sum "$(basename "${OUT_FPK}")" "$(basename "${OUT_BIN}")" > "${DIST_DIR}/SHA256SUMS"
echo "==> Done! Built: ${OUT_FPK} & ${OUT_BIN}"
ls -lh "${OUT_FPK}" "${OUT_BIN}"
cat "${DIST_DIR}/SHA256SUMS"
