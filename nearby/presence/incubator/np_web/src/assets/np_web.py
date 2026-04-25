# Copyright 2021-2022 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#      https://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

from collections import OrderedDict
import struct
import io
import typing

from bumble.colors import color
from bumble import hci
from bumble.device import Device
from bumble.core import AdvertisingData, UUID
from bumble.transport import open_transport
from bumble.transport.common import PacketReader, ParserSource
from bumble.helpers import PacketTracer

import pyodide
import pyodide.ffi
import js  # type: ignore


JS_EXPORTS = js.Object().as_object_map()
def js_export(func):
    JS_EXPORTS[func.__name__] = func
    return func


# NP service UUID as string
NP_SERVICE_UUID_STR = 'FCF1'
# Little endian representation of NP service UUID
NP_SERVICE_UUID_LE = bytes.fromhex('f1fc')


class NearbyPresenceDevice:
    def __init__(self, device: Device):
        self.device = device

    async def scan(
        self,
        callback: typing.Callable[[typing.Tuple[str, str, js.Uint8Array]], None],
    ):
        class ScannerListener(Device.Listener):
            def __init__(self):
                self._recently_seen_advs = LruSet(30)

            def on_advertisement(self, advertisement):
                for uuid, data in typing.cast(
                    list[tuple[UUID, bytes]],
                    advertisement.data.get_all(AdvertisingData.SERVICE_DATA_16_BIT_UUID)
                ):
                    if uuid.to_hex_str() == 'FCF1':
                        if not self._recently_seen_advs.recently_seen(data):
                            callback(('SCAN', uuid.to_hex_str(), pyodide.ffi.to_js(data)))

        await self.device.power_on()
        self.device.listener = ScannerListener()
        await self.device.start_scanning()

    async def advertise(self, service_data: js.Uint8Array):
        await self.device.power_on()
        self.device.advertising_data = bytes(
            AdvertisingData(
                [(AdvertisingData.SERVICE_DATA_16_BIT_UUID, NP_SERVICE_UUID_LE + service_data.to_py())]
            )
        )
        await self.device.start_advertising()

    async def power_off(self):
        await self.device.power_off()


class SnoopPacketReader:
    '''
    Reader that reads HCI packets from a "snoop" file (based on RFC 1761, but not
    exactly the same...)

    Copied from https://github.com/google/bumble/blob/main/apps/show.py
    '''

    DATALINK_H1 = 1001
    DATALINK_H4 = 1002
    DATALINK_BSCP = 1003
    DATALINK_H5 = 1004

    def __init__(self, source):
        self.source = source

        # Read the header
        identification_pattern = source.read(8)
        if identification_pattern.hex().lower() != '6274736e6f6f7000':
            raise ValueError(
                'not a valid snoop file, unexpected identification pattern'
            )
        (self.version_number, self.data_link_type) = struct.unpack(
            '>II', source.read(8)
        )
        if self.data_link_type not in (self.DATALINK_H4, self.DATALINK_H1):
            raise ValueError(f'datalink type {self.data_link_type} not supported')

    def next_packet(self):
        # Read the record header
        header = self.source.read(24)
        if len(header) < 24:
            return (0, None)
        (
            original_length,
            included_length,
            packet_flags,
            _cumulative_drops,
            _timestamp_seconds,
            _timestamp_microsecond,
        ) = struct.unpack('>IIIIII', header)

        # Abort on truncated packets
        if original_length != included_length:
            return (0, None)

        if self.data_link_type == self.DATALINK_H1:
            # The packet is un-encapsulated, look at the flags to figure out its type
            if packet_flags & 1:
                # Controller -> Host
                if packet_flags & 2:
                    packet_type = hci.HCI_EVENT_PACKET
                else:
                    packet_type = hci.HCI_ACL_DATA_PACKET
            else:
                # Host -> Controller
                if packet_flags & 2:
                    packet_type = hci.HCI_COMMAND_PACKET
                else:
                    packet_type = hci.HCI_ACL_DATA_PACKET

            return (
                packet_flags & 1,
                bytes([packet_type]) + self.source.read(included_length),
            )

        return (packet_flags & 1, self.source.read(included_length))


AdvertisementType: typing.TypeAlias = typing.Literal['SCAN', 'ADV']


def parse_hci_file(format, input: typing.IO[bytes]) -> list[tuple[AdvertisementType, UUID, bytes]]:
    '''Parses the given HCI log file and returns the result as a list of triples.

    Modified from https://github.com/google/bumble/blob/main/apps/show.py
    '''
    if format == 'h4':
        packet_reader = PacketReader(input)

        def read_next_packet():
            return (0, packet_reader.next_packet())

    else:
        packet_reader = SnoopPacketReader(input)
        read_next_packet = packet_reader.next_packet

    tracer = PacketTracer(emit_message=print)


    advertisements = []
    while True:
        try:
            (direction, packet) = read_next_packet()
            if packet is None:
                break
            hci_packet = hci.HCI_Packet.from_bytes(packet)
            if isinstance(hci_packet, (
                hci.HCI_LE_Advertising_Report_Event,
                hci.HCI_LE_Extended_Advertising_Report_Event,
            )):
                for report in hci_packet.reports:
                    adv_data = AdvertisingData.from_bytes(report.data)
                    for uuid, data in typing.cast(list[tuple[UUID, bytes]], adv_data.get_all(AdvertisingData.SERVICE_DATA_16_BIT_UUID)):
                        if uuid.to_hex_str() == 'FCF1':
                            advertisements.append(('SCAN', uuid, data))
            elif isinstance(hci_packet, hci.HCI_LE_Set_Extended_Advertising_Data_Command):
                adv_data = AdvertisingData.from_bytes(hci_packet.advertising_data)  # type: ignore
                for uuid, data in typing.cast(list[tuple[UUID, bytes]], adv_data.get_all(AdvertisingData.SERVICE_DATA_16_BIT_UUID)):
                    if uuid.to_hex_str() == 'FCF1':
                        advertisements.append(('ADV', uuid, data))

        except Exception as error:
            print(color(f'!!! {error}', 'red'))

    return advertisements

@js_export
async def parse_hci(blob):
    advertisements = parse_hci_file('snoop', io.BytesIO(blob.to_py()))
    return pyodide.ffi.to_js([
        (direction, uuid.to_hex_str(), pyodide.ffi.to_js(data))
        for direction, uuid, data in advertisements])

@js_export
async def parse_bugreport(blob):
    import zipfile
    zipio = io.BytesIO(blob.to_py())
    with zipfile.ZipFile(zipio) as zf:
        with zf.open('FS/data/misc/bluetooth/logs/btsnoop_hci.log') as log:
            advertisements = parse_hci_file('snoop', log)
            print('[DEBUG] advertisements:', advertisements)
            return pyodide.ffi.to_js([
                (direction, uuid.to_hex_str(), pyodide.ffi.to_js(data))
                for direction, uuid, data in advertisements])


@js_export
def create_bumble_device(websocket: js.WebSocket) -> NearbyPresenceDevice:
    class JsWebSocketSource(ParserSource):
        def __init__(self):
            super().__init__()
            def on_message(message: js.MessageEvent):
                array_buffer_promise = message.data.arrayBuffer()
                return array_buffer_promise.then(
                    lambda array_buffer: self.parser.feed_data(array_buffer.to_py()))
            websocket.onmessage = on_message

        def close(self):
            self.terminated.set_result('Closed')
            websocket.close()

    class JsWebSocketSink:
        def on_packet(self, packet):
            print('Sink on packet', packet)
            websocket.send(pyodide.ffi.to_js(packet))

    print('<<< connecting to HCI...')
    hci_source = JsWebSocketSource()
    hci_sink = JsWebSocketSink()
    bumble_device = Device.with_hci('Bumble', 'F0:F1:F2:F3:F4:F5', hci_source, hci_sink)
    return NearbyPresenceDevice(bumble_device)


T = typing.TypeVar('T')

class LruSet(typing.Generic[T]):
    """
    A bounded set which removes the least recently used item when adding an item
    causes the set to overflow its capacity.
    """

    def __init__(self, capacity: int):
        self._capacity = capacity
        self._set: OrderedDict[T, bool] = OrderedDict()

    def recently_seen(self, item: T) -> bool:
        """Reports the given item as seen, and returns whether the item was
        recently seen prior to that."""
        has_seen = self._set.get(item, False)
        self._set[item] = True
        self._set.move_to_end(item)
        if len(self._set) > self._capacity:
            self._set.popitem(last=False)
        return has_seen


JS_EXPORTS  # type: ignore
