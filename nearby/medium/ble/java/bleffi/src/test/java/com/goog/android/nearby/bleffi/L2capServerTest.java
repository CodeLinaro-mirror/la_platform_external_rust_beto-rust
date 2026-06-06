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
import static org.junit.Assert.assertNotNull;

import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothManager;
import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import com.goog.android.nearby.bleffi.L2capServer.BluetoothSocketImpl;
import java.io.IOException;
import java.nio.ByteBuffer;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowBluetoothServerSocket;
import org.robolectric.shadows.ShadowBluetoothSocket;

@RunWith(AndroidJUnit4.class)
public class L2capServerTest {
  @Before
  public void setUp() {
    Context context = ApplicationProvider.getApplicationContext();
    mAdapter = context.getSystemService(BluetoothManager.class).getAdapter();
    mL2capServer = new L2capServer(mAdapter);
    String bleAddress = "00:11:22:33:44:55";
    mRemoteDevice = mAdapter.getRemoteDevice(bleAddress);
  }

  @Test
  public void L2capServer_start_and_accept() throws IOException {
    L2capServer.BluetoothServerSocketImpl serverSocket =
        (L2capServer.BluetoothServerSocketImpl) mL2capServer.startL2capServer();

    ShadowBluetoothServerSocket shadowServerSocket = Shadow.extract(serverSocket.mServerSocket);
    shadowServerSocket.deviceConnected(mRemoteDevice);

    L2capServer.BluetoothSocketImpl socket = (BluetoothSocketImpl) serverSocket.accept();
    assertNotNull(socket);
    assertEquals(mRemoteDevice, socket.mSocket.getRemoteDevice());
  }

  @Test
  public void L2capServer_read() throws IOException {
    L2capServer.BluetoothServerSocketImpl serverSocket =
        (L2capServer.BluetoothServerSocketImpl) mL2capServer.startL2capServer();

    ShadowBluetoothServerSocket shadowServerSocket = Shadow.extract(serverSocket.mServerSocket);
    shadowServerSocket.deviceConnected(mRemoteDevice);

    L2capServer.BluetoothSocketImpl socket = (BluetoothSocketImpl) serverSocket.accept();
    ShadowBluetoothSocket shadowSocket = Shadow.extract(socket.mSocket);
    byte[] input_data = {1, 2, 3, 4};
    shadowSocket.getInputStreamFeeder().write(input_data);
    ByteBuffer dataBuffer = ByteBuffer.allocate(1024);
    int bytes = socket.read(dataBuffer);
    assertEquals(input_data.length, bytes);
    byte[] output_data = new byte[bytes];
    dataBuffer.flip();
    dataBuffer.get(output_data);
    assertArrayEquals(input_data, output_data);
  }

  @Test
  public void L2capServer_write() throws IOException {
    L2capServer.BluetoothServerSocketImpl serverSocket =
        (L2capServer.BluetoothServerSocketImpl) mL2capServer.startL2capServer();

    ShadowBluetoothServerSocket shadowServerSocket = Shadow.extract(serverSocket.mServerSocket);
    shadowServerSocket.deviceConnected(mRemoteDevice);

    L2capServer.BluetoothSocketImpl socket = (BluetoothSocketImpl) serverSocket.accept();
    byte[] input_data = {1, 2, 3, 4};
    socket.write(input_data);
    ShadowBluetoothSocket shadowSocket = Shadow.extract(socket.mSocket);
    byte[] output_data = new byte[input_data.length];
    int length = shadowSocket.getOutputStreamSink().read(output_data);
    assertEquals(input_data.length, length);
    assertArrayEquals(input_data, output_data);
  }

  BluetoothAdapter mAdapter;
  L2capServer mL2capServer;
  BluetoothDevice mRemoteDevice;
}
