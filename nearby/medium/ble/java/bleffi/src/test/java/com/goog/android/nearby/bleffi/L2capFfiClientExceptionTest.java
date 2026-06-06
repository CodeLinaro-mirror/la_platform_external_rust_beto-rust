/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 *
 * you may not use this file except in compliance with the License.
 *
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 *
 * distributed under the License is distributed on an "AS IS" BASIS,
 *
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 *
 * See the License for the specific language governing permissions and
 *
 * limitations under the License.
 *
 *
 */
package com.goog.android.nearby.bleffi;

import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;

import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.io.IOException;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;

@RunWith(AndroidJUnit4.class)
@Config(shadows = {ShadowBluetoothDevice.class, MyShadowBluetoothSocket.class})
public class L2capFfiClientExceptionTest {
  @Before
  public void setUp() {
    MyShadowBluetoothSocket.exceptionToThrow = null;
    Context context = ApplicationProvider.getApplicationContext();
    BleTest.initOnce(context);
    mBleFfiTest = new BleFfiTest(null);
  }

  @Test
  public void testL2capClient_create_connect_read_write() throws IOException {
    int psm = 0x1001;
    String mBleAddress = "00:11:22:33:44:55";
    long socketHandle = mBleFfiTest.createL2capClientSocket(mBleAddress, psm);
    assertNotEquals(0, socketHandle);

    L2capServer.BluetoothSocketImpl socket =
        (L2capServer.BluetoothSocketImpl) mBleFfiTest.getSocket(socketHandle);
    assertNotNull(socket);

    MyShadowBluetoothSocket.exceptionToThrow = new IOException("Test Exception");

    org.junit.Assert.assertFalse(mBleFfiTest.connect(socketHandle));
  }

  private BleFfiTest mBleFfiTest;
}
