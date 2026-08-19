/*
 * Copyright 2026 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package com.goog.android.nearby.bleffi;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import android.bluetooth.BluetoothServerSocket;
import android.bluetooth.BluetoothSocket;
import android.content.Context;
import androidx.test.core.app.ApplicationProvider;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import java.io.IOException;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.Implementation;
import org.robolectric.annotation.Implements;
import org.robolectric.shadow.api.Shadow;
import org.robolectric.shadows.ShadowBluetoothServerSocket;
import org.robolectric.shadows.ShadowBluetoothSocket;

@RunWith(AndroidJUnit4.class)
@Config(shadows = {L2capApiTest.ShadowBluetoothServerSocket.class, ShadowBluetoothDevice.class})
public class L2capApiTest {
  private Context mContext;
  private Api mApi;

  @Implements(BluetoothServerSocket.class)
  public static class ShadowBluetoothServerSocket
      extends org.robolectric.shadows.ShadowBluetoothServerSocket {
    public static final BlockingQueue<BluetoothSocket> queue = new LinkedBlockingQueue<>();
    private boolean closed = false;

    @Implementation
    protected BluetoothSocket accept() throws InterruptedException, IOException {
      BluetoothSocket socket = queue.take(); // Blocks until connection or poison pill
      if (closed) {
        throw new IOException("Socket closed");
      }
      return socket;
    }

    @Implementation
    protected void close() {
      closed = true;
      // Add a poison pill (null or dummy socket) to unblock the queue.take() in accept()
      queue.add(Shadow.newInstanceOf(BluetoothSocket.class));
    }

    @Implementation
    protected int getPsm() {
      return 1234;
    }
  }

  @Before
  public void setUp() {
    mContext = ApplicationProvider.getApplicationContext();
    mApi = Api.create(mContext);
    ShadowBluetoothServerSocket.queue.clear();
  }

  @Test(timeout = 5000)
  public void L2capApiServerReadAndWrite() throws Exception {
    long jniBle = mApi.getJniBle();
    assertNotEquals(0, jniBle);

    long serverHandle = mApi.startL2capListening(jniBle);
    assertNotEquals(0, serverHandle);

    BleFfi.BluetoothServerSocketInterface socket =
        (BleFfi.BluetoothServerSocketInterface) mApi.getServerSocket(serverHandle);
    int expectedPsm = socket.getPsm();
    int psm = mApi.getServerPsm(serverHandle);
    assertEquals(expectedPsm, psm);

    android.bluetooth.BluetoothAdapter adapter =
        mContext.getSystemService(android.bluetooth.BluetoothManager.class).getAdapter();
    android.bluetooth.BluetoothDevice device = adapter.getRemoteDevice("00:11:22:33:44:55");
    BluetoothSocket mockSocket =
        org.robolectric.util.ReflectionHelpers.callStaticMethod(
            org.robolectric.shadows.ShadowBluetoothSocket.class,
            "create",
            org.robolectric.util.ReflectionHelpers.ClassParameter.from(
                android.bluetooth.BluetoothDevice.class, device));
    ShadowBluetoothServerSocket.queue.add(mockSocket);

    // Now pull the connection, it should succeed!
    long connHandle = mApi.pullIncomingConnection(serverHandle);
    assertNotEquals(0, connHandle);

    // Write from Java, read from Rust
    byte[] inputData = {1, 2, 3, 4};
    ShadowBluetoothSocket shadowSocket = Shadow.extract(mockSocket);
    shadowSocket.getInputStreamFeeder().write(inputData);

    byte[] readBytes = mApi.readConnection(connHandle, inputData.length);
    assertArrayEquals(inputData, readBytes);

    // Write from Rust, read from Java
    byte[] inputData2 = {5, 6, 7, 8};
    assertTrue(mApi.writeConnection(connHandle, inputData2));

    byte[] outputData2 = new byte[inputData2.length];
    int length = shadowSocket.getOutputStreamSink().read(outputData2);
    assertEquals(inputData2.length, length);
    assertArrayEquals(inputData2, outputData2);

    // Clean up connection
    mApi.closeConnection(connHandle);
    mApi.stopL2capListening(serverHandle);
  }

  @Test(timeout = 5000)
  public void L2capApiClientReadAndWrite() throws Exception {
    long jniBle = mApi.getJniBle();
    assertNotEquals(0, jniBle);

    // Call connect_to_ble_l2cap_server. It should succeed and return a non-zero handle.
    long connHandle = mApi.connectToBleL2capServer(jniBle, "00:11:22:33:44:55", 1234);
    assertNotEquals(0, connHandle);

    BluetoothSocketImpl socketImpl = (BluetoothSocketImpl) mApi.getConnectionSocket(connHandle);
    BluetoothSocket socket = socketImpl.mSocket;
    ShadowBluetoothSocket shadowSocket = Shadow.extract(socket);

    // Write from Java, read from Rust client connection
    byte[] inputData = {10, 20, 30, 40};
    shadowSocket.getInputStreamFeeder().write(inputData);

    byte[] readBytes = mApi.readConnection(connHandle, inputData.length);
    assertArrayEquals(inputData, readBytes);

    // Write from Rust client connection, read from Java
    byte[] inputData2 = {50, 60, 70, 80};
    assertTrue(mApi.writeConnection(connHandle, inputData2));

    byte[] outputData2 = new byte[inputData2.length];
    int length = shadowSocket.getOutputStreamSink().read(outputData2);
    assertEquals(inputData2.length, length);
    assertArrayEquals(inputData2, outputData2);

    // Clean up connection
    mApi.closeConnection(connHandle);
  }

  @Test(timeout = 500)
  public void L2capApiServer_stopListening_shutsDownCleanlyWithoutTimeout() throws Exception {
    long jniBle = mApi.getJniBle();
    long serverHandle = mApi.startL2capListening(jniBle);

    // Give the Rust background thread a moment to enter the blocking accept() call
    Thread.sleep(100);

    long start = System.currentTimeMillis();

    // If the shutdown order in Rust is wrong, this will block until the Tokio timeout is hit.
    // If the order is correct (socket closed first), it unblocks accept() and returns instantly.
    mApi.stopL2capListening(serverHandle);

    long elapsed = System.currentTimeMillis() - start;

    // Assert that the shutdown was clean and didn't fall back to a long timeout
    assertTrue("stopL2capListening hit a timeout and left an orphaned thread!", elapsed < 200);
  }
}
