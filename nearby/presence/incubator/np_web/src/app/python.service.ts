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
import { loadPyodide } from 'pyodide';

export type PythonAdvPacket = ['ADV' | 'SCAN', string, Uint8Array]

// An interface for the Python object `NearbyPresenceDevice`.
export interface BumbleDevice {
  power_off(): Promise<void>
  scan(callback: (adv: PythonAdvPacket) => void): Promise<void>
  advertise(serviceData: Uint8Array): Promise<void>
}

@Injectable({
  providedIn: 'root'
})
export class PythonService {

  _indexPyPromise?: Promise<any>

  constructor() { }

  async loadPythonCode() {
    if (!this._indexPyPromise) {
      this._indexPyPromise = (async () => {
        const pyodide = await loadPyodide({
          indexURL: 'https://cdn.jsdelivr.net/pyodide/v0.23.4/full/'
        });
        // Explicitly installing the cryptography package because of https://github.com/google/bumble/issues/284
        await pyodide.loadPackage(['micropip', 'cryptography']);
        await pyodide.runPythonAsync('import micropip; await micropip.install("bumble==0.0.167")')
        const index_py_str = await (await fetch('assets/np_web.py')).text();
        return await pyodide.runPythonAsync(index_py_str);
      })();
    }
    return await this._indexPyPromise;
  }

  async loadBugReport(blob: ArrayBuffer) {
    const { parse_bugreport, ..._ } = await this.loadPythonCode();
    return await parse_bugreport(blob);
  }

  async loadHciLogs(blob: ArrayBuffer) {
    const { parse_hci, ..._ } = await this.loadPythonCode();
    return await parse_hci(blob);
  }

  async createBumbleDevice(wsAddress: string): Promise<BumbleDevice> {
    const createWebSocket = (address: string) => new Promise((accept, reject) => {
      const ws = new WebSocket(address)
      ws.onopen = () => { accept(ws) }
      ws.onerror = reject
    })
    const ws = await createWebSocket(wsAddress)
    const { create_bumble_device, ..._ } = await this.loadPythonCode()
    return create_bumble_device(ws)
  }
}
