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

import { TestBed } from '@angular/core/testing';

import { PythonService } from './python.service';

describe('PythonService', () => {
  let service: PythonService;

  beforeEach(() => {
    TestBed.configureTestingModule({});
    service = TestBed.inject(PythonService);
  });

  it('should be created', () => {
    expect(service).toBeTruthy();
  });

  describe('loadPythonCode', () => {
    it('should load successfully', async () => {
      await service.loadPythonCode();
    },
    // This test loads Pyodide and Bumble over the network and the initializes
    // the wasm module, which can take a while. This is useful to catch failures
    // caused by dependencies changing underneath us, unless we vendor all of
    // that code.
    20000);
  });
});
