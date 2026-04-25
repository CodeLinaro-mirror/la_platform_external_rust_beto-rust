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

import { DefaultUrlSerializer } from '@angular/router';
import { exportedForTesting } from './app.module';

describe('AppModule', () => {
  describe('UrlSerializerWithOAuth', () => {
    const defaultSerializer = new DefaultUrlSerializer()
    const serializer = new exportedForTesting.UrlSerializerWithOAuth()
    it('should keep normal URLs', () => {
      expect(serializer.parse("")).toEqual(defaultSerializer.parse(""))
      expect(serializer.parse("/testing")).toEqual(defaultSerializer.parse("/testing"))
      expect(serializer.parse("/oauth")).toEqual(defaultSerializer.parse("/oauth"))
      expect(serializer.parse("/oauth?access_token=test")).toEqual(defaultSerializer.parse("/oauth?access_token=test"))
    })
    it('should rewrite OAuth redirect URLs', () => {
      const tree = serializer.parse("access_token=test&state=foo")
      expect(tree.queryParams).toEqual({ 'access_token': 'test', 'state': 'foo' })
      expect(tree.root).toEqual(defaultSerializer.parse("/oauth?access_token=test&state=foo").root)
    })
  })
})
