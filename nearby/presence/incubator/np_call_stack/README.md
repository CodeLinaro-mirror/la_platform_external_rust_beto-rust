# Call stack size measuring

This project exercises `np_adv::deserialize_advertisement` in order to measure the stack usage of that function. Measuring the stack size is useful for memory-constrained embedded environments such as the CHRE on Android. This relies on the [cargo-call-stack](https://github.com/japaric/cargo-call-stack) tool.

### Installation

There are a few patches needed to make `cargo call-stack` work properly, and those are included in the fork https://github.com/mauricelam/cargo-call-stack. You can install it using `cargo install`:

```sh
cargo install --git https://github.com/mauricelam/cargo-call-stack --rev c570d663af7da1dc8d2cae28c6b808f726dbaced
```

### Usage

CHRE is expected to run on `thumbv8m.base-none-eabi`, but `cargo call-stack` doesn't support that, so we use `thumbv7m-none-eabi` as a stand-in:

```sh
cargo +nightly call-stack --bin np_call_stack --target thumbv7m-none-eabi --build-std=core,alloc,compiler_builtins -v _start > call-stack.dot
```

This will generate a graphviz `dot` file that illustrates the max stack usage for each of the (non-inlined) function calls. Sometimes it may be helpful to have `#[inline(never)]` or `#[inline(always)]` to ask the compiler to always or never inline a particular function. Because that affects the optimizations the compiler can do, sometimes it can result in drastic changes in the stack usage e.g. by eliminating a part of the call tree.

The `--ignore-unknown-functions` and `--warn-unknown-functions` can be used if the analysis fails due to unknown functions, and you still want to continue with the analysis and ignore the risk of inaccurate numbers. Ignore will completely ignore the functions with the given prefix, and warn will emit a log in the output when it encounters an unknown with the prefix.

### Testing no-alloc build

In addition to using this project for `cargo call-stack`, this can also be used with `cargo build` to test if this build (and therefore the `np_adv` dependency) is no-alloc compatible. If there are parts in the dependency tree that is using the `alloc` crate, the compilation will fail with the error message below:

```sh
$ cargo build
error: no global memory allocator found but one is required; link to std or add `#[global_allocator]` to a static item that implements the GlobalAlloc trait
```

This is enforced in CI. If this happens, you can probably get clues about what is adding this dependency by searching for `extern crate alloc` that are not gated under the `feature = "alloc"`, and by searching for `alloc` or `std` in `cargo tree -e features`.
