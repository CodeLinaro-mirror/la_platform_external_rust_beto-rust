#!/bin/bash
# Copyright 2026 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

# HTTP/3 Multi-Process Throughput Benchmark
#
# WHY WE NEED THIS SETUP:
# The standard loopback unit tests (http3_test) run both the Client and Server
# in the same OS process on a single multi-threaded Tokio runtime. Low-level OS
# tracing (strace) reveals that this causes severe thread contention, with the
# threads spending 66% of their CPU time blocked on futex calls. This creates
# an artificial performance ceiling of ~400 Mbps.
#
# This benchmark runs the Client and Server in two completely separate OS
# processes using real UDP loopback sockets, isolating their Tokio thread pools
# and eliminating futex contention to accurately measure the unthrottled raw
# processing throughput of the wrapper.
#
# HOW TO RUN THE TEST:
# Run this script directly from the google3 workspace root:
#
#   ./third_party/beto_core/nearby/unified_protocol/http3/perf_benchmark.sh
#
# The script will automatically:
#   1. Build the perf_harness binary.
#   2. Start the Server in the background (logging to a local scratch/ folder).
#   3. Sequentially run 10MB, 100MB, and 500MB transfers.
#   4. Print a formatted throughput summary table.
#   5. Gracefully clean up all background processes.

set -e

# Parse optional version argument (only v2 supported)
VERSION=${1:-v2}
if [ "$VERSION" != "v2" ]; then
    echo "Error: Invalid version '$VERSION'. Only 'v2' is supported."
    exit 1
fi

# Resolve workspace root
WORKSPACE_ROOT=$(blaze info workspace 2>/dev/null || echo ".")
cd "$WORKSPACE_ROOT"

TARGET="//third_party/beto_core/nearby/unified_protocol/http3:perf_harness"
BINARY="./blaze-bin/third_party/beto_core/nearby/unified_protocol/http3/perf_harness"

echo "=================================================="
echo "Building performance harness..."
echo "=================================================="
blaze build "$TARGET"

# Create a temporary scratch directory inside the crate for logs
mkdir -p third_party/beto_core/nearby/unified_protocol/http3/scratch

# Ensure any orphaned servers are cleaned up on exit
trap 'if [ -n "$SERVER_PID" ]; then kill $SERVER_PID 2>/dev/null || true; fi' EXIT

SIZES=(10 100 500)
declare -A SPEEDS

echo "=================================================="
echo "Starting Multi-Process Performance Benchmark..."
echo "=================================================="

for SIZE in "${SIZES[@]}"; do
    echo "--------------------------------------------------"
    echo "Running $SIZE MB Transfer..."
    echo "--------------------------------------------------"

    # Start server in background
    "$BINARY" --server 127.0.0.1:8080 > third_party/beto_core/nearby/unified_protocol/http3/scratch/server_$SIZE.log 2>&1 &
    SERVER_PID=$!

    # Give server a moment to bind
    sleep 1

    # Run client and capture output
    OUTPUT=$("$BINARY" --client 127.0.0.1:8080 $SIZE)
    echo "$OUTPUT"

    # Extract throughput speed (Mbps) using portable awk
    SPEED=$(echo "$OUTPUT" | awk -F'[()]' '/Mbps/ {print $2}' | awk '{print $1}')
    if [ -z "$SPEED" ]; then
        SPEED="FAILED"
    fi
    SPEEDS[$SIZE]=$SPEED

    # Shut down server cleanly
    kill -0 $SERVER_PID 2>/dev/null && kill $SERVER_PID 2>/dev/null || true
    wait $SERVER_PID 2>/dev/null || true
    SERVER_PID=""
done

echo "=================================================="
echo "BENCHMARK SUMMARY"
echo "=================================================="
printf "%-10s | %-15s\n" "Size (MB)" "Throughput"
echo "----------------------------------------"
for SIZE in "${SIZES[@]}"; do
    printf "%-10s | %-15s\n" "$SIZE MB" "${SPEEDS[$SIZE]} Mbps"
done
echo "=================================================="
