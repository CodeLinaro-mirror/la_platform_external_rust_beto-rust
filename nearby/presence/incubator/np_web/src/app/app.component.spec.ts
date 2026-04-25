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
import { RouterTestingModule } from "@angular/router/testing";
import { AppComponent } from './app.component';
import { ActivatedRoute } from '@angular/router';
import { of } from 'rxjs';
import { ErrorToStringPipe } from './error-to-string.pipe';
import { FormsModule } from '@angular/forms';

describe('AppComponent', () => {
  beforeEach(() => {
    return TestBed.configureTestingModule({
      imports: [
        RouterTestingModule,
        FormsModule,
      ],
      declarations: [
        AppComponent,
        ErrorToStringPipe,
      ],
      providers: [
        {
          provide: ActivatedRoute,
          useValue: {
            queryParams: of({})
          }
        }
      ]
    });
  });

  it('should create the app', () => {
    const fixture = TestBed.createComponent(AppComponent);
    const app = fixture.componentInstance;
    expect(app).toBeTruthy();
  });

  it(`should have as title 'np_web'`, () => {
    const fixture = TestBed.createComponent(AppComponent);
    const app = fixture.componentInstance;
    expect(app.title).toEqual('np_web');
  });

  it(`compareDataSourceForSelector`, () => {
    const fixture = TestBed.createComponent(AppComponent);
    const app = fixture.componentInstance;
    expect(app.compareDataSourceForSelector({}, {})).toBeTrue();
    expect(app.compareDataSourceForSelector({ example: 'test.py' }, { example: 'test.py' })).toBeTrue();
    expect(app.compareDataSourceForSelector({ example: 'test.py' }, { })).toBeFalse();
    expect(app.compareDataSourceForSelector({ example: 'test.py' }, { example: 'foobar.yaml' })).toBeFalse();

    // Bytes are ignored for selector purposes
    expect(app.compareDataSourceForSelector({ bytes: new Uint8Array([1, 2, 3]) }, { bytes: new Uint8Array([1, 2, 3]) })).toBeTrue();
    expect(app.compareDataSourceForSelector({ bytes: new Uint8Array([1, 2, 3]) }, { bytes: new Uint8Array([4, 5, 6]) })).toBeTrue();
  });
});
