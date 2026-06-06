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

import { ChangeDetectorRef, Component } from '@angular/core';
import { AppStateService } from './app-state.service';
import { OperatorFunction, ReplaySubject, distinctUntilChanged, map } from 'rxjs';
import * as _ from 'lodash-es';
import { PythonService, PythonAdvPacket, BumbleDevice } from './python.service';
import { ActivatedRoute, Router } from '@angular/router';
import { bytesToHex, hexToBytes } from './util';
import * as EXAMPLES from './example_files.json';
import { NpSharedCredentialJson } from './credentials';

interface DataSource {
  example?: string,
  file?: File,
  bytes?: Uint8Array,
  yamlStr?: string,
  hexBytes?: string,
}

/**
 * Serialized version of `DataSource` that is safe for us in URL params.
 */
interface DataSourceUrlParams {
  example?: string,
  bytes?: string,
  yamlStr?: string
}

function dataSourceToUrl(dataSource: DataSource): DataSourceUrlParams {
  return _.omitBy({
    example: dataSource.example,
    bytes: dataSource.bytes ? bytesToHex(dataSource.bytes) : undefined,
    yamlStr: dataSource.yamlStr
  }, _.isUndefined)
}

function dataSourceFromUrl(urlParams: DataSourceUrlParams): DataSource {
  return _.omitBy({
    example: urlParams.example,
    bytes: urlParams.bytes ? hexToBytes(urlParams.bytes) : undefined,
    yamlStr: urlParams.yamlStr
  }, _.isUndefined)
}

/**
 * Map function for rxjs stream that only maps the first emitted value.
 * Subsequent values are passed-through as-is.
 */
function mapFirst<T, R>(mapper: (value: T) => R): OperatorFunction<T, T | R> {
  return map((value, index) => index === 0 ? mapper(value) : value)
}

class AdvPacket {
  constructor(
    public direction: 'ADV' | 'SCAN',
    public hexServiceUuid: string,
    public payload: Uint8Array) { }
}

@Component({
  selector: 'app-root',
  templateUrl: './app.component.html',
  styleUrls: ['./app.component.scss']
})
export class AppComponent {
  title = 'np_web'
  dataSource = new ReplaySubject<DataSource>(1)
  draggedFiles: File[] = []
  loadedPackets: any[] = []
  selectedDevice: 'bumblebridge' | 'netsim' | 'disconnected' = 'disconnected'
  device?: BumbleDevice

  EXAMPLE_FILES = Array.from(EXAMPLES)

  constructor(public appState: AppStateService, public python: PythonService, route: ActivatedRoute,
    private router: Router, private changeDetector: ChangeDetectorRef) {
    appState.init()

    this.dataSource.subscribe(async (value) => {
      console.log('data source change', value)
      if (value.example) {
        const response = await fetch(value.example)
        this.appState.dataSource.next(await response.text())
      } else if (value.file) {
        this.appState.dataSource.next(await value.file.text())
      } else if (value.bytes) {
        this.appState.dataSource.next(value.bytes)
      } else if (value.yamlStr) {
        this.appState.dataSource.next(value.yamlStr)
      } else if (value.hexBytes) {
        this.appState.dataSource.next(value.hexBytes)
      }
    })

    this.dataSource.pipe(
      map(dataSourceToUrl),
      distinctUntilChanged(_.isEqual),
    ).subscribe((dataSource) => this.router.navigate([], { queryParams: dataSource }))

    route.queryParams.pipe(
      map(dataSourceFromUrl),
      // Set the default example if nothing is provided in the URL params
      mapFirst(dataSource => _.isEmpty(dataSource) ? { example: 'examples/v0_nearby_share_adv.yaml' } : dataSource),
      distinctUntilChanged(_.isEqual),
    ).subscribe(this.dataSource)

    const loadedCredentials = localStorage.getItem('loaded_credentials')
    if (loadedCredentials) {
      const credentials: { [account: string]: NpSharedCredentialJson[] } = {
        ...this.appState.credentials.value,
        ...JSON.parse(loadedCredentials)
      }
      this.appState.credentials.next(credentials)
    }
  }

  async onDropFile(event: DragEvent) {
    console.log(event)
    event.preventDefault()

    const file = event.dataTransfer?.files[0];
    if (file) {
      console.log('dropped file received', file)
      if (file.type === 'application/x-yaml') {
        this.draggedFiles.push(file);
        this.dataSource.next({ file: file })
      } else if (file.type === 'application/zip') {
        const advertisements = await this.python.loadBugReport(await file.arrayBuffer())
        this.loadedPackets = advertisements.map((adv: PythonAdvPacket) => new AdvPacket(...adv))
      } else {
        const header = file.slice(0, 7);
        if (await header.text() === 'btsnoop') {
          const advertisements = await this.python.loadHciLogs(await file.arrayBuffer())
          this.loadedPackets = advertisements.map((adv: PythonAdvPacket) => new AdvPacket(...adv))
        }
      }
    }
  }

  compareDataSourceForSelector(a?: DataSource, b?: DataSource): boolean {
    return _.isEqual({ file: a?.file, example: a?.example }, { file: b?.file, example: b?.example })
  }

  updateFileSelector(dataSource: DataSource) {
    if (dataSource.file || dataSource.example) {
      this.dataSource.next(dataSource)
    }
  }

  async onStartScan() {
    if (!this.device) {
      alert('Connect a device to advertise')
      return
    }
    try {
      await this.device.scan((adv) => {
        this.loadedPackets.push(new AdvPacket(...adv))
      })
    } catch (e: any) {
      console.log(e)
      alert(`Scan failed: ${e}`)
    }
  }

  async advertise(advBytes: Uint8Array) {
    if (!this.device) {
      alert('Connect a device to advertise')
      return
    }
    try {
      if (advBytes instanceof Uint8Array) {
        await this.device.advertise(advBytes)
      }
    } catch (e: any) {
      alert(`Adverising failed: ${e}`)
    }
  }

  async setSelectedDevice(deviceType: 'bumblebridge' | 'netsim' | 'disconnected') {
    switch (deviceType) {
      case 'bumblebridge':
        if (this.device) {
          await this.device.power_off()
          this.device = undefined
        }
        try {
          this.device = await this.python.createBumbleDevice('ws://127.0.0.1:46599')
        } catch (e: any) {
          console.log(e)
          alert(`Failed to open websocket`)
          this.selectedDevice = 'disconnected'
        }
        break
      case 'netsim':
        if (this.device) {
          await this.device.power_off()
          this.device = undefined
        }
        try {
          this.device = await this.python.createBumbleDevice('ws://127.0.0.1:7681/v1/websocket/bt')
        } catch (e: any) {
          if (e.target instanceof WebSocket) {
            try {
              console.log('Failed on "v1/websocket/bt". Trying older URL')
              // Websocket endpoint from older version of netsim
              this.device = await this.python.createBumbleDevice(
                'ws://127.0.0.1:7681/v1/websocket?name=wsdevice&kind=BLUETOOTH')
            } catch (e: any) {
              console.log(e)
              alert(`Failed to open websocket`)
              this.selectedDevice = 'disconnected'
            }
          } else {
            console.log(e)
            alert(`Failed to open websocket`)
            this.selectedDevice = 'disconnected'
          }
        }
        break
      case 'disconnected':
        if (this.device) {
          await this.device.power_off()
          this.device = undefined
        }
        break
      default:
        alert(`Unexpected device type ${deviceType}`)
        this.selectedDevice = 'disconnected'
        if (this.device) {
          await this.device.power_off()
          this.device = undefined
        }
        break
    }
  }

  private createPopupWindow(title: string, data: string) {
    const win = window.open('', 'credential', 'location=0,status=0,width=600,height=600')
    if (win) {
      const titleElement = win.document.createElement('h1')
      titleElement.innerText = title
      const preElement = win.document.createElement('pre')
      preElement.innerText = data
      win.document.body.replaceChildren(titleElement, preElement)
    }
  }

  onCredentialClicked(account: string) {
    this.createPopupWindow(
      `Credentials for ${account}`,
      JSON.stringify(this.appState.credentials.value[account], null, 2)
    )
  }

  onLocalCredentialClicked() {
    this.createPopupWindow(
      "Local credentials",
      JSON.stringify(this.appState.localCredentials, null, 2)
    )
  }

  async onLoadFromServer() {
    (window as any).oauthTokenCallback = async (token: string) => {
      const nearbyResponse = await fetch('https://nearbypresence-pa.googleapis.com/v1/presence/users/me/devices/*/publicCertificates',
        { headers: { 'Authorization': `Bearer ${token}` } }
      )
      const nearbyResponseJson = await nearbyResponse.json()
      console.log('credentials', nearbyResponseJson)

      const userInfoResponse = await fetch('https://www.googleapis.com/oauth2/v3/userinfo',
        { headers: { 'Authorization': `Bearer ${token}` } }
      )
      const userInfo = await userInfoResponse.json()
      this.appState.credentials.value[userInfo.email] = nearbyResponseJson.publicCertificates ?? []
      this.saveCredentialsToLocalStorage()
      this.changeDetector.detectChanges()
    }
    window.open(`${document.baseURI}/#/oauth?ontoken=oauthTokenCallback`, 'oauth', 'location=0,status=0,width=600,height=600')
  }

  saveCredentialsToLocalStorage() {
    localStorage.setItem('loaded_credentials', JSON.stringify(this.appState.credentials.value))
  }

  showWebSocketHelp() {
    alert(
      `Connects to a locally running device for scanning and advertising.

"netsim" allows connecting to a locally running Android emulator, and should be \
available by default as long as an emulator ("netsimd") is running.

"bumble bridge" allows connecting to a websocket-server created by bumble \
(https://github.com/google/bumble) that forwards HCI packets on port 46599:
      python apps/hci_bridge.py ws-server:127.0.0.1:46599 usb:0`)
  }

  // Export for use in angular expressions in .html file
  hexToBytes = hexToBytes
}
