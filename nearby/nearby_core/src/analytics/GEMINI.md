This file explains the analytics module and its test.

* The ../analytics.rs provides clients the `get_logger()` function to get a AnalyticsLogger which can be used to log analytics events. When the `get_logger()` is first called, a backend service (which is actually a backend thread) is started, AnalyticsLogger acts as sender to send log via a channel, and the backend serivce consume the events from the channel.

* loggers.rs defines the AnalayticsLogger.

* service.rs defines the backend service (thread) and the channel. When the backend thread recieves events from the channel, it corelates events of the same session together and calls Clearcut API to upload those events.

* To debug and verify tests, run the below command:
```shell
REST_LOG=INFO cargo test --manifest-path nearby/Cargo.toml -p nearby_core analytics
```