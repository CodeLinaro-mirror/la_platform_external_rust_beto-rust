# Android Bluetooth Proxy

A command-line client program and Android-based host application which
allows a client to direct an attached Android device to advertise or
scan for BLE advertisement payloads under a given service ID.
Communication is accomplished via Mobly issuing RPCs over `adb`.

## Android advertising snippet .apk (`android/`)

To support the functionality of the client script,
attached devices to be used as bluetooth proxies must have
the `android_bluetooth_proxy.apk` binary installed with
all required runtime permissions granted. A pre-built
version of the `apk` is made available under `android/apk`,
and may be installed straightforwardly on all attached
Android devices to a Unix system by running:

```
cargo run -p np_cli -- install-adb-proxy-snippet
```

The snippet APK may also be re-built from source on Unix
the `rebuild_snippet.sh` shell script. This requires a system-wide
installation of `gradle` [any version], together with an installed
Android SDK distribution set in the `ANDROID_SDK_ROOT` environment variable.


## Client script (`client/`)

The client-side Python script (`android_bluetooth_proxy.py`) may
be used to remotely invoke functionality of the Android advertising snippet
through `adb`. See its documentation [printed when running the script
without arguments] for usage information.

To run properly, the script requires Python >3.0 with a copy of Google's
Mobly module made available to the system, i.e: via a virtualenv inside of which
you have run `pip install mobly`.
