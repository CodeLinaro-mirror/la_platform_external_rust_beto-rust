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

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;

import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.io.IOException;
import java.nio.ByteBuffer;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowBluetoothSocket;

@RunWith(AndroidJUnit4.class)
@Config(
    shadows = {
      ShadowBluetoothDevice.class,
    })
public class L2capFfiClientTest {
  @Before
  public void setUp() {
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

    org.junit.Assert.assertTrue(mBleFfiTest.connect(socketHandle));

    ShadowBluetoothSocket shadowSocket = Shadow.extract(socket.mSocket);

    // Write from Java, read from Rust
    byte[] inputData = {1, 2, 3, 4};
    shadowSocket.getInputStreamFeeder().write(inputData);
    ByteBuffer dataBuffer = ByteBuffer.allocateDirect(1024);
    int readBytes = mBleFfiTest.L2capRead(socketHandle, dataBuffer);
    assertEquals(inputData.length, readBytes);
    byte[] outputData = new byte[readBytes];
    dataBuffer.get(outputData);
    assertArrayEquals(inputData, outputData);

    // Write from Rust, read from Java
    byte[] inputData2 = {5, 6, 7, 8};
    mBleFfiTest.write(socketHandle, inputData2);
    byte[] outputData2 = new byte[inputData2.length];
    int length = shadowSocket.getOutputStreamSink().read(outputData2);
    assertEquals(inputData2.length, length);
    assertArrayEquals(inputData2, outputData2);

    mBleFfiTest.closeSocket(socketHandle);
  }

  private BleFfiTest mBleFfiTest;
}
