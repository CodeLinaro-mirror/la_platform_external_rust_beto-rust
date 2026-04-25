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

import { NgModule } from '@angular/core';
import { BrowserModule } from '@angular/platform-browser';

import { AppComponent } from './app.component';
import { FormsModule } from '@angular/forms';
import { ErrorToStringPipe } from './error-to-string.pipe';
import { DefaultUrlSerializer, RouterModule, Routes, UrlSerializer, UrlTree } from '@angular/router';
import { BootstrapComponent } from './bootstrap.component';
import { OAuthComponent } from './oauth/oauth.component';
import { HashLocationStrategy, LocationStrategy } from '@angular/common';

const routes: Routes = [
  { path: '', component: AppComponent },
  { path: 'oauth', component: OAuthComponent },
]

class UrlSerializerWithOAuth extends DefaultUrlSerializer {
  override parse(url: string): UrlTree {
    if (url.indexOf('access_token=') !== -1) {
      // The OAuth redirects to the root page, with "#" followed by "state=" and "access_token=" in
      // some arbitrary order. Rewrite this to go to the OAuth component.
      const tree = super.parse(`/oauth?${url}`)
      if (tree.queryParamMap.has('access_token') && tree.queryParamMap.has('state')) {
        return tree
      }
    }
    return super.parse(url)
  }
}

@NgModule({
  declarations: [
    AppComponent,
    BootstrapComponent,
    ErrorToStringPipe,
    OAuthComponent,
  ],
  imports: [
    BrowserModule,
    FormsModule,
    RouterModule.forRoot(routes)
  ],
  providers: [
    Location,
    { provide: LocationStrategy, useClass: HashLocationStrategy },
    { provide: UrlSerializer, useClass: UrlSerializerWithOAuth },
  ],
  bootstrap: [BootstrapComponent]
})
export class AppModule { }

export const exportedForTesting = {
  UrlSerializerWithOAuth
}
