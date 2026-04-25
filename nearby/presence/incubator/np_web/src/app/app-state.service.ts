/**
 * Copyright 2023 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

import { Injectable } from '@angular/core';
import { BehaviorSubject, Observable, OperatorFunction, Subject, combineLatestWith, distinctUntilChanged, filter, map } from 'rxjs';
import init, { init_log, NpWasm } from 'np_wasm/pkg/np_wasm.js';
import * as _ from 'lodash-es';
import { bytesToHex } from './util';
import { NpLocalCredentialJson, NpSharedCredentialJson } from './credentials';

interface BuildInfo {
  timestamp: string,
  commit: string,
}

@Injectable({
  providedIn: 'root'
})
export class AppStateService {

  npwasm: NpWasm | undefined
  dataSource = new BehaviorSubject<string | Uint8Array | Error>('')

  yaml = new Subject<string | Error>()
  debugStr = new Subject<string | Error>()
  advBytes = new BehaviorSubject<Uint8Array | Error>(new Error('Uninitialized'))
  advHexBytes = new Subject<string | Error>()
  credentials = new BehaviorSubject<{ [key: string]: NpSharedCredentialJson[] }>({
    // Credential used in https://github.com/google/nearby/blob/fb1f01717f5f11f726ac1aaa8b8f35accb51c5ba/presence/implementation/advertisement_decoder_test.cc#L73
    'advertisement_decoder_test.cc': [{
      secretId: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=',  // Arbitrary 32 byte ID
      secretKey: 'zNskien8rEKzk0i4lB7Rmh02DnXgmMjBXmscwrYgzTk=',
      metadataEncryptionKeyTag: '37kKH5sf4o0Yu8ylIkC1zCzLX41SiaPLZOs1QcphS7Q=',
      trustType: 'TRUST_TYPE_PRIVATE'
    }]
  })
  localCredentials: NpLocalCredentialJson[] = []

  buildInfo(): BuildInfo | undefined {
    return this.npwasm ? NpWasm.build_info() : undefined
  }

  async init(): Promise<void> {
    await init('wasm/np_wasm_bg.wasm')
    init_log()
    this.npwasm = new NpWasm()

    this.localCredentials = this.npwasm.get_local_credentials()

    this.yaml.pipe(
      distinctUntilChanged(),
      catchingMap((yamlOrError) =>
        typeof yamlOrError === 'string' ? this.npwasm!.yaml_to_advertisement_debug_string(yamlOrError) : yamlOrError)
    ).subscribe(this.debugStr)

    this.advBytes.pipe(
      distinctUntilChanged(_.isEqual),
      catchingMap(bytesOrError => (bytesOrError instanceof Uint8Array) ? bytesToHex(bytesOrError) : bytesOrError)
    ).subscribe(this.advHexBytes)

    const errorSource = this.dataSource.pipe(filter(source => source instanceof Error)) as Observable<Error>
    const yamlSource = this.dataSource.pipe(filter(source => typeof source === 'string')) as Observable<string>
    const bytesSource = this.dataSource.pipe(filter(source => source instanceof Uint8Array)) as Observable<Uint8Array>

    yamlSource.subscribe(this.yaml)
    yamlSource.pipe(
      catchingMap(yaml => this.npwasm!.yaml_to_advertisement_bytes(yaml))
    ).subscribe(this.advBytes)

    const credentialUpdate = new Subject<void>();

    bytesSource.subscribe(this.advBytes)
    bytesSource.pipe(
      combineLatestWith(credentialUpdate),
      catchingMap(([bytes, _]) => this.npwasm!.adv_bytes_to_yaml(bytes))
    ).subscribe(this.yaml)

    errorSource.subscribe(source => {
      this.yaml.next(source)
      this.advBytes.next(source)
    })

    this.credentials.subscribe(creds => {
      const flatCreds = Object.entries(creds).flatMap(([k, v]: [string, NpSharedCredentialJson[]]) => v)
      this.npwasm?.save_shared_credentials(flatCreds)
      credentialUpdate.next()
    });
  }
}

export function catchingMap<T, R>(project: (value: T, index: number) => R): OperatorFunction<T, R | Error> {
  return map((value: T, index: number) => {
    try {
      return project(value, index)
    } catch (e) {
      if (e instanceof Error) {
        return e
      }
      return new Error('' + e)
    }
  })
}
