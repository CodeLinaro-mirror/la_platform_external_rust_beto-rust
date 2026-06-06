#!/bin/bash
# Copyright 2026 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
#
# you may not use this file except in compliance with the License.
#
# You may obtain a copy of the License at
#
# http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
#
# distributed under the License is distributed on an "AS IS" BASIS,
#
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
#
# See the License for the specific language governing permissions and
#
# limitations under the License.
#
#
# This script builds the BetoCore Rust library and Kotlin bindings,
# packages them, uploads to x20, and then runs the integration tests
# against the uploaded artifacts.
#
# Usage:
#   ./run_betocore_test.sh --mdb_group=<YOUR_MDB_GROUP> [OPTIONS]
#
# Examples:
#   ./run_betocore_test.sh --mdb_group=nearby-eng
#   ./run_betocore_test.sh --mdb_group=nearby-eng --use_local_devices=true
#   ./run_betocore_test.sh --mdb_group=nearby-eng --citc=my_client
#   ./run_betocore_test.sh --use_local_devices=true --citc=my_client --mdb_group=nearby-eng

# Exit immediately if a command exits with a non-zero status.
set -e

source gbash.sh || exit

DEFINE_string mdb_group --required "" "MDB group to run Mobile Harness tests as."
DEFINE_bool use_local_devices false "Use locally connected Android devices via Mobly Py Test."
DEFINE_string citc "" "Existing CITC client name to use. If empty, a temporary one is created."

gbash::init_google "$@"

# --- Configuration ---
# --- Generate Random CITC Client and zip file Name ---
TIMESTAMP=$(date +%Y%m%d_%H%M%S)
RANDOM_SUFFIX=$(head /dev/urandom | tr -dc A-Za-z0-9 | head -c 6)
EXISTING_CITC_CLIENT="${FLAGS_citc}"

if [[ -n "${EXISTING_CITC_CLIENT}" ]]; then
  CITC_CLIENT_NAME="${EXISTING_CITC_CLIENT}"
  DELETE_CITC="false"
  echo "INFO: Using existing CITC client name: ${CITC_CLIENT_NAME}"
else
  CITC_CLIENT_NAME="betocore_test_${TIMESTAMP}_${RANDOM_SUFFIX}"
  DELETE_CITC="true"
  echo "INFO: Generated CITC client name: ${CITC_CLIENT_NAME}"
fi
ZIP_NAME="betocore_test_${TIMESTAMP}_${RANDOM_SUFFIX}.zip"

# --- Determine project paths based on current directory ---
CURRENT_PATH=$(pwd)
BETO_ROOT_DIR=""
TEMP_PATH="${CURRENT_PATH}"

# Walk up the directory tree to find the 'beto-rust' root
while [[ "${TEMP_PATH}" != "/" && "${TEMP_PATH}" != "." ]]; do
  if [[ "$(basename "${TEMP_PATH}")" == "beto-rust" ]]; then
    BETO_ROOT_DIR="${TEMP_PATH}"
    break
  fi
  PARENT=$(dirname "${TEMP_PATH}")
  if [[ "${PARENT}" == "${TEMP_PATH}" ]]; then
    break
  fi
  TEMP_PATH="${PARENT}"
done

if [[ -z "${BETO_ROOT_DIR}" ]]; then
  echo "ERROR: The script must be run from within a 'beto-rust' project directory tree." >&2
  echo "Current path: ${CURRENT_PATH}" >&2
  exit 1
fi
echo "INFO: Detected beto-rust project root at: ${BETO_ROOT_DIR}"

TARGET_ARCH="aarch64-linux-android"
BUILD_TYPE="debug"
LIB_NAME="libbetocore.so"

RUST_PROJECT_DIR="${BETO_ROOT_DIR}/nearby/nearby_core_ffi"
TARGET_BASE_DIR="${CARGO_TARGET_DIR:-${BETO_ROOT_DIR}/nearby/target}"
SO_FILE_PATH="${TARGET_BASE_DIR}/${TARGET_ARCH}/${BUILD_TYPE}/${LIB_NAME}"
X20_DEST_DIR="/x20/teams/oxide/testing-artifacts"
KOTLIN_SRC_DIR="kotlin/src/main/kotlin"
X20_ZIP_PATH="${X20_DEST_DIR}/${ZIP_NAME}"

# --- Global variable for Blaze exit code ---
BLAZE_EXIT_CODE=0

# --- Cleanup Function ---
function cleanup() {
  local exit_code=$?
  # Use BLAZE_EXIT_CODE if the script didn't fail before blaze test
  if [[ $exit_code -eq 0 && $BLAZE_EXIT_CODE -ne 0 ]]; then
      exit_code=$BLAZE_EXIT_CODE
  fi

  echo "INFO: Script exiting with status $exit_code"
  echo "INFO: Performing cleanup..."

  # Remove the trap to prevent recursion if cleanup commands fail
  trap - EXIT

  if [[ -d "${STAGING_DIR:-}" ]]; then
    echo "INFO: Cleaning up temporary artifact: ${STAGING_DIR}"
    rm -rf "${STAGING_DIR}"
  fi

  if [[ -f "${TEMP_ZIP_PATH:-}" ]]; then
      echo "INFO: Cleaning up temporary local ZIP: ${TEMP_ZIP_PATH}"
      rm -f "${TEMP_ZIP_PATH}"
  fi

  echo "INFO: Attempting to delete ${X20_ZIP_PATH} from x20..."
  if fileutil test -f "${X20_ZIP_PATH}"; then
    fileutil rm -f "${X20_ZIP_PATH}" || echo "WARN: Failed to delete ${X20_ZIP_PATH} from x20."
  else
    echo "INFO: ${X20_ZIP_PATH} not found on x20."
  fi

  # Go back to the original directory before deleting the client
  cd "${ORIGINAL_DIR}"

  # Check if CITC client exists before attempting deletion
  if [[ "${DELETE_CITC}" == "true" ]]; then
    if g4 clients -u "${USER}" | grep -q "client ${USER}:${CITC_CLIENT_NAME}:"; then
      echo "INFO: Deleting CITC client: ${CITC_CLIENT_NAME}"
      g4 citc -d -f "${CITC_CLIENT_NAME}"
    else
      echo "INFO: CITC client ${CITC_CLIENT_NAME} not found or already deleted."
    fi
  else
    echo "INFO: Skipping deletion for existing CITC client: ${CITC_CLIENT_NAME}"
  fi

  echo "INFO: Returned to original directory."
  echo "INFO: Script finished."
  exit $exit_code
}

# --- Set the trap for EXIT ---
trap cleanup EXIT

# --- Save current directory ---
ORIGINAL_DIR=$(pwd)
echo "INFO: Original directory: $ORIGINAL_DIR"

# --- Build and Generate Bindings ---
echo "INFO: Navigating to Rust project directory: $RUST_PROJECT_DIR"
cd "$RUST_PROJECT_DIR"

echo "INFO: Building Rust code for Android (arm64-v8a)..."
cargo ndk -t arm64-v8a build

echo "INFO: Generating Kotlin bindings..."
cargo run -p uniffi_bindgen@0.1.0 generate --library "$SO_FILE_PATH" --language kotlin --out-dir "$KOTLIN_SRC_DIR"

echo "INFO: Build and binding generation complete."

# --- Prepare Staging Directory for ZIP ---
STAGING_DIR=$(mktemp -d)
echo "INFO: Created temporary staging directory: $STAGING_DIR"

# Copy the Kotlin directory
cp -r "${KOTLIN_SRC_DIR}/" "${STAGING_DIR}/kotlin/"
echo "INFO: Copied Kotlin sources to staging."

# Copy the .so file
cp "$SO_FILE_PATH" "${STAGING_DIR}/"
echo "INFO: Copied $LIB_NAME to staging."

# --- Create ZIP Archive ---
TEMP_ZIP_PATH=$(mktemp -u)/"${ZIP_NAME}"
mkdir -p "$(dirname "${TEMP_ZIP_PATH}")"
echo "INFO: Creating ZIP archive at $TEMP_ZIP_PATH ..."
(cd "$STAGING_DIR" && zip -r "$TEMP_ZIP_PATH" ./)
echo "INFO: ZIP archive created."

# --- Upload ZIP to x20 ---
echo "INFO: Uploading $TEMP_ZIP_PATH to $X20_ZIP_PATH ..."
fileutil cp -f "$TEMP_ZIP_PATH" "$X20_ZIP_PATH"
echo "INFO: Upload to x20 complete."

# --- Cleanup Staging and Local ZIP ---
echo "INFO: Cleaning up temporary staging directory: $STAGING_DIR"
rm -rf "$STAGING_DIR"
STAGING_DIR=""
echo "INFO: Cleaning up temporary local ZIP: $TEMP_ZIP_PATH"
rm -f "$TEMP_ZIP_PATH"
TEMP_ZIP_PATH=""

# --- CITC Client and Blaze Test ---
if [[ "${DELETE_CITC}" == "true" ]]; then
  echo "INFO: Creating and switching to CITC client: $CITC_CLIENT_NAME"
  CITC_DIR=$(p4 g4d -f "$CITC_CLIENT_NAME")
else
  echo "INFO: Switching to existing CITC client: $CITC_CLIENT_NAME"
  CITC_DIR=$(p4 g4d "$CITC_CLIENT_NAME")
fi
cd "$CITC_DIR"
echo "INFO: Switched to CITC client directory: $CITC_DIR"

echo "INFO: Running Blaze test..."
# Run blaze test and allow script to continue even if it fails
set +e

if (( FLAGS_use_local_devices )); then
  echo "INFO: Testing with LOCAL DEVICES..."
  blaze test \
    --android_platforms=//buildenv/platforms/android:arm64-v8a \
    --test_output=streamed \
    --test_timeout=1200 \
    --test_arg=--nomobly_android_start_emulators \
    --test_arg=--mobly_android_wildcard_config \
    --action_env=ARTIFACT_ZIP="$X20_ZIP_PATH" \
    //third_party/beto_core/nearby/integration_testing/tests:betocore_test_suite_py_test
  BLAZE_EXIT_CODE=$?
else
  echo "INFO: Testing with Mobile Harness lab devices..."
  blaze test \
    --test_arg=--run_as="${FLAGS_mdb_group}" \
    --android_platforms=//buildenv/platforms/android:arm64-v8a \
    --notest_loasd \
    --test_output=streamed \
    --test_timeout=1200 \
    --action_env=ARTIFACT_ZIP="$X20_ZIP_PATH" \
    //third_party/beto_core/nearby/integration_testing/tests:betocore_test_suite
  BLAZE_EXIT_CODE=$?
fi

set -e

if [[ $BLAZE_EXIT_CODE -ne 0 ]]; then
  echo "ERROR: Blaze test failed with exit code $BLAZE_EXIT_CODE"
  # Exit will be handled by the trap, which will use BLAZE_EXIT_CODE
  exit 1
fi

echo "INFO: Blaze test passed."
# Normal exit will also trigger the cleanup trap
exit 0
