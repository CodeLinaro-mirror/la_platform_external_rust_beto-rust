# Nearby Presence Web Tool

To use this tool, visit go/np-web.

## Prerequisite

Install `wasm-pack` and the NPM dependencies.

```sh
$ cargo install wasm-pack
$ npm install
```

## Development server

Run `npx ng serve` for a dev server. Navigate to `http://localhost:4200/`. The application will automatically reload if you change any of the source files.

If you changed any of the Rust code, you'll need to run `wasm-pack` to rebuild the `.wasm` file:

```sh
$ wasm-pack build np_wasm --debug --target web
# OR
$ wasm-pack build np_wasm --target web
```

## Code scaffolding

Run `npx ng generate component component-name` to generate a new component. You can also use `npx ng generate directive|pipe|service|class|guard|interface|enum|module`.

## Build

Run `npx ng build` to build the project. The build artifacts will be stored in the `dist/` directory.

If you are planning to host this below the root path (e.g. http://example.com/some/path/to/np_web),
then you'll need to specify the base href during the build, e.g.
`npx ng build --base-href=/some/path/to/np_web/`. Be sure to include both the starting and trailing
slashes.

Similar to `npx ng serve` above, before running `npx ng build` you'll need to run `wasm-pack` to generate the `.wasm` file:

```sh
$ wasm-pack build np_wasm --debug --target web
# OR
$ wasm-pack build np_wasm --target web
```

## Running unit tests

Run `npx ng test` to execute the unit tests via [Karma](https://karma-runner.github.io).

## Running end-to-end tests

Run `npx ng e2e` to execute the end-to-end tests via a platform of your choice. To use this command, you need to first add a package that implements end-to-end testing capabilities.

## Further help

To get more help on the Angular CLI use `npx ng help` or go check out the [Angular CLI Overview and Command Reference](https://angular.io/cli) page.


## Additional notes

* To serve regular asset files (like any images or `.wasm` or `.py` files), you'll need to configure
  the `assets` section in `angular.json`.
* On the Rust side, it is compiled with `wasm32-unknown-unknown`. There is `std` support but things
  like filesystem and net won't work.
* Pyodide is the CPython-compiled-to-wasm runner, which uses emscripten underneath. Things like
  filesystem support gets inherited from emscripten for that reason
  ([docs](https://emscripten.org/docs/porting/files/file_systems_overview.html)).
* In this app, Python and Rust don't directly talk to each other, they just rely on the JavaScript
  layer to shuttle data back and forth.
* The Pyodide code (the javascript entry point, the corresponding wasm file, and some additional
  `.whl`s that it downloads are loaded from Pyodide's CDN. The
  [`bumble`](https://github.com/google/bumble) package, and future added invocations to
  `micropip.install`, are downloaded from PyPI at runtime.


This project was generated with [Angular CLI](https://github.com/angular/angular-cli) version 16.1.4.
