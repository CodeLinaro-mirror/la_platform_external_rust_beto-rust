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

import { ErrorToStringPipe } from './error-to-string.pipe';

describe('ErrorToStringPipe', () => {
  it('string should return string', () => {
    const pipe = new ErrorToStringPipe();
    expect(pipe.transform('this is a string')).toEqual('this is a string');
  });

  it('null should be empty string', () => {
    const pipe = new ErrorToStringPipe();
    expect(pipe.transform(null)).toEqual('');
  });

  it('error should be stringified', () => {
    const pipe = new ErrorToStringPipe();
    expect(pipe.transform(new Error('Error message'))).toEqual('Error: Error message');
  });
});
