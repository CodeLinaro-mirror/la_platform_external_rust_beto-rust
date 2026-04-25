#!/usr/bin/env python3
# Copyright 2023 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#      http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

"""CLI to advertise or scan over BLE using an attached Android device

android_bluetooth_proxy is a simple command-line utility which allows
a host computer to instruct an Android device (over adb + Mobly) to broadcast
a BLE advertisement and/or scan for BLE advertisement payloads under a given
service UUID. Advertisement payloads are represented in base64 for easy
interoperation with other tools.
"""

import sys

from mobly.controllers import android_device
from collections.abc import Sequence


USAGE_STRING = """Usage:
android_bluetooth_proxy advertise [device_serial] [extended?]
[service_uuid] [timeout] [advertisement_data]
  Advertises the given base-64-encoded advertisement_data over BLE
  as an advertisement for a service with the given service_uuid,
  with the specified advertisement time-out, and a specification
  of whether or not the advertisement is meant to be broadcasted
  as a legacy (<BT 5.0) advertisement or an extended (BT 5.0) advertisement.

android_bluetooth_proxy scan [device_serial] [service_uuid] [timeout]
  Scans for advertisements with the given service_uuid over BLE
  until the specified timeout is reached. If successful, the resulting
  base-64-encoded advertisement payloads will be printed to stdout,
  with each separate advertisement payload appearing on its own line.
  If unsuccessful, an error message will be printed to stderr."""


def print_usage():
  print(USAGE_STRING)
  sys.exit(1)


def eprint(*args, **kwargs):
  print(*args, file=sys.stderr, **kwargs)


def find_device(device_serial: str) -> android_device.AndroidDevice:
  serials = android_device.list_adb_devices()
  if not serials:
    eprint("No devices were detected by adb")
    sys.exit(1)
  if device_serial not in serials:
    eprint("The specified device was not found by adb")
    sys.exit(1)
  result = android_device.get_instances([device_serial])[0]
  # Ensure that we can load up the target snippet on the device
  result.load_snippet("bt", "com.google.ambient.bluetooth_advertiser_tool")
  return result


def main(argv: Sequence[str]) -> None:
  if len(argv) < 5:
    print_usage()
  subcommand = argv[1]
  if subcommand == "advertise":
    device_serial, extended, service_uuid, timeout, advertisement_data = argv[
        2:
    ]

    device = find_device(device_serial)
    extended = extended == 'True'
    timeout = int(timeout)

    maybe_error = device.bt.broadcastAdvertisement(
        extended, service_uuid, advertisement_data, timeout
    )
    if maybe_error != "":
      eprint(maybe_error)
      sys.exit(1)

  elif subcommand == "scan":
    device_serial, service_uuid, timeout = argv[2:]

    device = find_device(device_serial)
    timeout = int(timeout)

    scanResult = device.bt.scanForAdvertisements(service_uuid, timeout)

    if "failure_reason" in scanResult:
      reason = scanResult["failure_reason"][0]
      eprint(reason)
      sys.exit(1)

    payloads = scanResult["payloads"]
    for payload in payloads:
      print(payload)
  else:
    eprint("Unrecognized subcommand")
    print_usage()


if __name__ == "__main__":
  main(sys.argv)
