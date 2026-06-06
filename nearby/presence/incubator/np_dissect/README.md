# Wireshark dissector for Nearby Presence advertisements

`np_dissect` is a plugin for Wireshark, the widely used packet-analyzer. It adds analysis info for
Nearby Presence BLE advertisements to the Wireshark UI.

## Installation

1. Download and install Wireshark 4.1 from https://www.wireshark.org/download/automated/ (or
   https://github.com/wireshark/wireshark/actions/workflows/ubuntu.yml for Ubuntu based systems).
   This version of Wireshark is not stable yet, but is necessary to be able to dissect service data
   in BLE advertisements (which Nearby Presence uses).
2. Run `install.sh` in this directory. It generates `np_dissect.lua` in the Wireshark config
   directory, and builds the necessary Rust depenedencies.
3. Open Wireshark and start analyzing packets. The display filter
   `btcommon.eir_ad.entry.uuid_16 == 0xfcf1` can be used to filter the display to only Nearby
   Presence advertisements.

## Obtaining packets in Wireshark

The dissector works with anything that generates pcap / pcapng files or anything that feeds
Bluetooth packets into Wireshark. Here are some options for development on Android:

### Option 1: `cargo install btsnoop-extcap`

[`btsnoop-extcap`](https://crates.io/crates/btsnoop-extcap) is an extcap program (a Wireshark plugin
that feeds packet data into Wireshark) that takes live Bluetooth HCI logs from an Android device
and displays them in Wireshark.

### Option 2: `btsnooz.py`

Use [`btsnooz.py`](https://cs.android.com/android/platform/superproject/+/master:packages/modules/Bluetooth/system/tools/scripts/btsnooz.py)
to extract the HCI logs from an Android bug report.

### Option 3: From `FS/data/misc/bluetooth/logs` in a bugreport

If you have a bugreport zip file, you can extract the logs from
`FS/data/misc/bluetooth/logs/btsnoop_hci.log`, and open it in Wireshark.

## Developing the dissector

`develop.sh` sets up the environment for developing this dissector.

What that script does under the hood:
1. Replace the file in `~/.config/wireshark/plugins/np_dissect.lua` with a symlink to the file in
   this directory
2. Run Wireshark with the environment variable `NP_DISSECTOR_DYLIB_PATH` pointing to the dylib under
   `target/debug`. It also sets the environment variable `RUST_LOG=debug` to show debug logging in
   the terminal output.

Every time you make a change, you need to:
1. Rebuild using `cargo build`
2. Reload the plugin in Wireshark using Analyze > Reload Lua Plugins.
