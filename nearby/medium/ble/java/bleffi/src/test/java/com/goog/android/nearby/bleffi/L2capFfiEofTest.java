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

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertNotNull;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.io.IOException;
import java.nio.ByteBuffer;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowBluetoothServerSocket;
import org.robolectric.shadows.ShadowBluetoothSocket;

@RunWith(AndroidJUnit4.class)
public class L2capFfiEofTest {
  @Before
  public void setUp() {
    Context context = ApplicationProvider.getApplicationContext();
    BleTest.initOnce(context);
    mBleFfiTest = new BleFfiTest(null);
    BluetoothAdapter mAdapter = context.getSystemService(BluetoothManager.class).getAdapter();
    String bleAddress = "00:11:22:33:44:55";
    mRemoteDevice = mAdapter.getRemoteDevice(bleAddress);
  }

  @Test
  public void testL2capServer_read_eof() throws IOException {
    long serverHandle = mBleFfiTest.startL2capServer();
    assertNotEquals(0, serverHandle);

    L2capServer.BluetoothServerSocketImpl serverSocket =
        (L2capServer.BluetoothServerSocketImpl) mBleFfiTest.getServerSocket(serverHandle);
    assertNotNull(serverSocket);
    ShadowBluetoothServerSocket shadowServerSocket = Shadow.extract(serverSocket.mServerSocket);
    shadowServerSocket.deviceConnected(mRemoteDevice);

    long socketHandle = mBleFfiTest.accept(serverHandle);
    assertNotEquals(0, socketHandle);

    L2capServer.BluetoothSocketImpl socket =
        (L2capServer.BluetoothSocketImpl) mBleFfiTest.getSocket(socketHandle);
    assertNotNull(socket);

    ShadowBluetoothSocket shadowSocket = Shadow.extract(socket.mSocket);

    // Close from Java, should trigger EOF in Rust
    shadowSocket.getInputStreamFeeder().close();

    ByteBuffer dataBuffer = ByteBuffer.allocateDirect(1024);
    int readBytes = mBleFfiTest.L2capRead(socketHandle, dataBuffer);
    assertEquals(-1, readBytes);

    mBleFfiTest.closeSocket(socketHandle);
    mBleFfiTest.stopL2capServer(serverHandle);
  }

  private BleFfiTest mBleFfiTest;
  private BluetoothDevice mRemoteDevice;
}
