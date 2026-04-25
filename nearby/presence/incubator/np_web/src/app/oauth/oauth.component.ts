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

import { Component } from '@angular/core'
import { ActivatedRoute } from '@angular/router'

const OAUTH_URL = `https://accounts.google.com/o/oauth2/v2/auth`

/**
 * Component for handling OAuth. This component is expected to be opened in a new window only, by
 * `AppComponent.onLoadFromServer`.
 *
 * When it starts, it expects a `ontoken` parameter, which is the key to lookup the callback
 * function in `window.opener` (in the global namespace). The callback function takes one argument
 * which is the access token.
 *
 * It then redirects the whole page to `OAUTH_URL` for users to approve the OAuth, which will then
 * redirect back to this page with the fragment `#access_token=<token>&state=ontoken=<ontoken>`,
 * and this page will look up and call the openers ontoken callback and close itself.
 */
@Component({
  selector: 'app-oauth',
  templateUrl: './oauth.component.html',
  styleUrls: ['./oauth.component.scss']
})
export class OAuthComponent {

  message: string = 'Loading...'

  constructor(private route: ActivatedRoute) {
  }

  _queryToObject(query: string): { [key: string]: string } {
    const obj: { [key: string]: string } = {}
    for (const param of query.split('&')) {
      const [key, ...values] = param.split('=')
      obj[key] = values.join('=')
    }
    return obj
  }

  ngOnInit() {
    if (this.route.snapshot.queryParams['access_token']) {  // Redirect back from the oauth page
      this.message = "Sending OAuth token to parent page"
      const token = this.route.snapshot.queryParams['access_token']
      const stateQuery = this._queryToObject(this.route.snapshot.queryParams['state'])
      const tokenCallbackKey = stateQuery['ontoken']
      window.opener[tokenCallbackKey](token)
      window.close()
    } else if (this.route.snapshot.queryParams['ontoken']) {
      // ontoken contains the key in the opener's global "window" object to call when we
      // successfully get the OAuth token.
      this.message = "Redirecting to OAuth page..."
      const authUrl = new URL(OAUTH_URL)
      const selfUrl = new URL(location.href)
      authUrl.searchParams.append(
        'scope',
        [
          'https://www.googleapis.com/auth/nearbypresence-pa',
          'https://www.googleapis.com/auth/userinfo.email'
        ].join(' ')
      )
      authUrl.searchParams.append('response_type', 'token')
      authUrl.searchParams.append('state', `ontoken=${this.route.snapshot.queryParams['ontoken']}`)
      authUrl.searchParams.append(
        'client_id',
        '529980259242-uhscfkqmk6894f8ktu7iclit3jh4r99e.apps.googleusercontent.com'
      )
      let path = removeSuffix(selfUrl.pathname, "/")
      path = removeSuffix(path, "/index.html")
      authUrl.searchParams.append('redirect_uri', `${selfUrl.protocol}//${selfUrl.host}${path}`)
      location.href = authUrl.toString()
    } else {
      this.message = 'Internal error: "token" or "ontoken" expected in query params'
    }
  }
}

function removeSuffix(str: string, suffix: string): string {
  return str.endsWith(suffix) ? str.slice(0, str.length - suffix.length) : str;
}

export const exportedForTesting = {
  removeSuffix
}
