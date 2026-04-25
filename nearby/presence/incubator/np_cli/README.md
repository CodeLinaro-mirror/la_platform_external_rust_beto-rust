# Nearby Presence CLI

## Running it

To see available subcommands (
set [logging level](https://docs.rs/env_logger/0.9.0/env_logger/) env var as desired):

```
RUST_LOG=debug cargo run -- --help
```

## Platform-specific Setup

### Attached Android devices via `android_bluetooth_proxy.py` (All Platforms)

`np_cli` has the ability to advertise and scan using `adb`-attached Android
devices via the `android_bluetooth_proxy` host Python script.

To enable this functionality, install the device-side snippet apk
under `android_bluetooth_proxy/android` on each device that you would like
to use for advertising or scanning, and add the `android_bluetooth_proxy/client`
directory to your system PATH environment variable. You may then use any of the
`*ThroughAdbProxy` variants of `np_cli` commands by passing an Android
device serial [as shown in `adb devices`] as the first command-line argument.
See the help for individual commands for more detailed usage information.

### MacOS

If commands that use bluetooth (`scan`/`broadcast`) die immediately without
asking for system Bluetooth permissions, try adding your terminal emulator
(Terminal.app or iTerm2.app) to the Bluetooth approved list in System Settings.

### Linux (host machine)

#### bluez

Linux's bluetooth stack (bluez) hasn't yet stabilized the ability to both scan and advertise, so we need to turn that
on.

As of bluez 5.65, in `/etc/bluetooth/main.conf`, enable experimental DBus interfaces so we can
use `org.bluez.AdvertisementMonitorManager1`:

```
Experimental = true
```

Once that's done, restart bluetooth services:

```
sudo service bluetooth restart
```

This allows bluez hci devices to support the `org.bluez.AdvertisementMonitorManager1` DBus interface.

#### dbus

If you want to inspect the dbus objects provided by this tool while it's running with d-feet, you'll need to open up the
permissions a bit. Annoyingly, changing this requires a reboot to work (restarting dbus basically restarts the system
anyway).

`/etc/dbus-1/system.d/np-cli-bluetooth.conf`:

```xml
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
        "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>

    <!-- permissive policy while tinkering with NP CLI -->

    <!-- Let d-feet introspection work -->
    <policy user="YOUR USERNAME HERE">
        <allow send_type="*"/>
    </policy>

</busconfig>

```

## Bumble

Using [Bumble](https://google.github.io/bumble/index.html), a standalone
Bluetooth stack, avoids the limitations of any particular OS's built-in
Bluetooth stack by communicating directly with the BT device.
This means, for instance, that you can advertise any data you like on macOS,
which otherwise limits you to just local name and service UUIDs only.

Calling Bumble from Rust still requires that a suitable Python environment be
present, so to avoid imposing Python setup tasks on non-Bumble users, Bumble
support is disabled unless the `bumble` Cargo feature is enabled.

### Setup

To _use_ Bumble, you only need a virtualenv with bumble and its dependencies. To
_edit_ Bumble or its Rust integration, you'll need a Bumble clone as well. These
instructions use
[virtualenvwrapper](https://virtualenvwrapper.readthedocs.io/en/latest/),
but feel free to use any of the other 672 python environment tools if you
prefer.

#### Python setup for using Bumble

```
mkvirtualenv bumble
workon bumble
pip install --upgrade pip
pip install bumble
```

#### Python setup for developing Bumble (Python or its Rust wrapper)

Clone Bumble.
Currently, [this branch](https://github.com/google/bumble/pull/207)
is needed, but perhaps by the time you read this, it will have been merged and
the upstream main branch will work.

Create a Python environment for Bumble and its dependencies. In the `bumble` dir
you cloned above:

```
mkvirtualenv bumble
workon bumble
pip install --upgrade pip
pip install ".[build,test,development,documentation]"
```

#### Using Bumble with Rust

In each shell used to run `np_cli`, you'll need to use that
virtualenv created above so that the correct Python interpreter is used:

```
workon bumble
```

Now, you can finally run a command! Substitute the PYTHONPATH as needed for your
virtualenv:

```
PYTHONPATH=path to .../.virtualenvs/bumble/lib/python3.11/site-packages/ \
    cargo run --features bumble -- scan help
```

Because of the `bumble` cargo feature, that should show `bumble` as one of the
available subcommands representing the various Bluetooth implementations.

### Bumble transports

Bumble supports a number
of [transports](https://google.github.io/bumble/transports/index.html). Two are
likely of particular interest, but any of them should be usable with the CLI.

#### `android-netsim`

This is what Android Studio (as of this writing, canary only) uses as the
virtual Bluetooth environment for emulators, but it's not specific to emulators.
Anything that speaks HCI, like Bumble, can participate. To scan traffic while an
emulator (or another Bumble instance) makes BLE advertisements via netsim:

```
PYTHONPATH=... cargo run --features bumble -- \
  scan bumble --transport android-netsim
```

#### `usb`

Bumble can also work with Bluetooth dongles connected via USB:

- Asus BT-500 (recommended): full-featured once firmware is loaded.
  Bumble will apply firmware as needed when connecting to a device once you've
  downloaded the firmware with the Bumble CLI's `firmware realtek download`
  subcommand. Available at [go/stuff](go/stuff) and other typical vendors.
- [Laird 851](https://www.lairdconnect.com/wireless-modules/bluetooth-modules/bluetooth-5-modules/bt860-series-bluetooth-module): lacks extended advertisement support, but doesn't need
  firmware. Limited availability, but [DigiKey](https://www.digikey.com/en/products/detail/laird-connectivity-inc/BT851/8251358)
  has it.

In the Bumble project's `rust` subdir (not this project), use the `usb probe`
subcommand to find the transport ids for your Bluetooth devices. This command
does not use the Python bumble library, so no `PYTHONPATH` is required, though
having an active virtualenv is still needed so that libpython can be found:

```
cargo run --features bumble-tools --bin bumble usb probe
```

Devices detected as Bluetooth will have a yellow background highlight for
the `ID` header, and the `Bumble Transport Name` will be in blue instead of red.

Example for a BT dongle:

```
ID 04B4:F901
  Bumble Transport Names: usb:0 or usb:04B4:F901 or usb:04B4:F901/XXXXXXXXX
  Bus/Device:             000/010
  Class:                  Wireless Controller
  Subclass/Protocol:      1/1 [Bluetooth]
  Serial:                 XXXXXXXXX
  Manufacturer:           Cypress Semi
  Product:                CYW20704A2
```

Not a BT dongle:

```
ID 046D:082D
  Bumble Transport Names: usb:046D:082D or usb:046D:082D/XXXXXXXXX
  Bus/Device:             000/004
  Class:                  Miscellaneous
  Subclass/Protocol:      2/1
  Serial:                 XXXXXXXXX
  Product:                HD Pro Webcam C920
```

Armed with the `usb:` id, you can now scan your office space for NP
advertisements:

```
PYTHONPATH=... cargo run --features bumble -- \
scan bumble --transport usb:0
```

Then, advertise some NP data on another BT dongle (`usb:1`) and watch it get
picked up by the scanner:

```
PYTHONPATH=... cargo run --features bumble -- \
  broadcast bumble --transport usb:1 \
  examples/v0_nearby_share_adv.yaml
```

By default, Bumble will populate various device configuration details. And unless given a device configuration file, the
CLI specifies a device name of "NP CLI Bumble" and an address of "F0:F1:F2:F3:F4:F5" and allows Bumble to populate the
rest.

However, a `--device-config` json file can be used to override any of Bumble's default device details.
[This example](https://github.com/google/bumble/blob/main/examples/device1.json)
should work fine for simple usage.

```
PYTHONPATH=... cargo run --features bumble -- \
  broadcast bumble --transport usb:1 \
  --device-config path/to/device.json \
  examples/v0_nearby_share_adv.yaml
```

## Auth

In order to access the NP service we need to get an oauth token with the required scope, but since the scope is private
it is hidden from the consent page and only visible to 1p applications. Our CLI is not a 1p app, so your account will
need to be allow-listed in order to get a token with this scope. To allow-list your account, request to join the following
google group: <br>
`beto-bypass-disallowed-on-consent-page-external@google.com`

### Non @google test accounts

If you are testing with a non @google test account there are some additional steps needed to allowlist your account.
 - Reach out to nwadih@ or gwhitevega@ to add the account to g/beto-bypass-disallowed-on-consent-page-external
 - and  huili@ to add your test account as a test user in the pantheon portal

After your account is allow-listed you can log in to the cli with the login command from root, ie: <br>
`cd np-cli && cargo run -- login` which will open your default browser with a login page

## Misc tools

https://ukbaz.github.io/howto/beacon_scan_cmd_line.html has some good tips, namely:

- In one terminal, run `bluetoothctl` -> `scan on`
- In another, run `sudo btmon` for very verbose output of everything BT happening
