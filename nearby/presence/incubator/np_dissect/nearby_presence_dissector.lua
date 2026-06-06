-- Copyright 2023 Google LLC
--
-- Licensed under the Apache License, Version 2.0 (the "License");
-- you may not use this file except in compliance with the License.
-- You may obtain a copy of the License at
--
--     http://www.apache.org/licenses/LICENSE-2.0
--
-- Unless required by applicable law or agreed to in writing, software
-- distributed under the License is distributed on an "AS IS" BASIS,
-- WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
-- See the License for the specific language governing permissions and
-- limitations under the License.

-- The Nearby Presence dissector. This dissector can be used with Wireshark by placing in the
-- Wireshark configuration directory, which is shown in About Wireshark > Folders > Personal Lua
-- Plugins. On Mac and Linux, the path is typically ~/.config/wireshark/plugins.
--
-- See README.md for development instructions.
--
-- Spec references:
--   go/nearby-specs-working-doc
--   go/nearby-specs-cheatsheet

local function get_development_cpath(_unused)
    local cpath = os.getenv("NP_DISSECTOR_DYLIB_PATH")
    if not cpath then
        report_failure(
            "NP dissector is in development mode but not started with develop.sh. Either start " ..
            "Wireshark with develop.sh, or reinstall in production mode using install.sh.")
        return ""
    end
    return cpath
end

-- package.cpath is a semicolon separated list, but we only need one file.
-- The value is replaced by `install.rs` during installation.
package.cpath = get_development_cpath("REPLACED BY install.rs")

local np_dissect = require('np_dissect')

local nearby_presence = Proto("nearby_presence", "Nearby Presence")

local V0_DE_TYPES = {
    [0] = "Salt",
    [1] = "Private Identity",
    [2] = "Trusted Identity",
    [3] = "Public Identity",
    [4] = "Provisioned Identity",
    [5] = "TX power",
    [6] = "Action",
    [7] = "Model ID",
    [8] = "Finder Ephemeral Identifier",
    [9] = "Account Key",
    [0xA] = "Connection Status",
    [0xB] = "Battery",
    [0xC] = "Model Name",
    [0xD] = "Undefined / Reserved for future use",
    [0xE] = "Undefined / Reserved for future use",
    [0xF] = "Undefined / Reserved for future use",
    [0x10] = "Undefined / Reserved for future use",
    [0x11] = "Cast ID",
    [0x12] = "Deduplication hint",
    [0x13] = "Context sync sequence number",
    [0x14] = "Connectivity Info",
    [0x15] = "Connectivity Capability",
}

local V1_DE_TYPES = { table.unpack(V0_DE_TYPES) }
V1_DE_TYPES[0x10] = "Encryption Information"

local DE_V0_LENGTH_OFFSET = {
    [1] = 16, -- Private identity
    [2] = 16, -- Trusted identity
    [4] = 16, -- Provisioned identity
    [8] = 15, -- Finder Ephemeral Identifier
}

local V0_ACTIONS = np_dissect.V0_ACTIONS
local V0_ACTIONS_HISTORICAL_HINT = {
    [12] = " (was Finder before May 2023)",
    [13] = " (was FastPairAndSass before May 2023)",
    [14] = " (was PresenceManager before May 2023)",
}

-- https://docs.google.com/spreadsheets/d/1Rq7oXVIBaj4sTL-0-2ao526Llm2ACL1Xg1TXGf8ok2w/edit#gid=0
local V1_ACTIONS = {
    [0] = "Reserved for Google / D2DI",
    [1] = "Reserved for Google / D2DI",
    [2] = "Reserved for Google / D2DI",
    [3] = "Reserved for Google / D2DI",
    [4] = "Reserved for Google / D2DI",
    [5] = "Reserved for Google / D2DI",
    [6] = "Reserved for Google / D2DI",
    [7] = "Reserved for Google / D2DI",
    [8] = "Active Unlock",
    [9] = "Nearby Share (non-public identity)",
    [10] = "Instant Tethering",
    [11] = "Phone Hub",
    [12] = "Presence Manager (was Tap to Transfer before May 2023)",
    [13] = "Finder",
    [14] = "Fast Pair and SASS",
    [15] = "Tap to Transfer (was Presence Manager before May 2023)",
}

function dissect_action_v0(tvb, tree)
    tree:add(nearby_presence.fields.de_v0_action_sequence_number, tvb(0, 1))
    for action_number, action_name in pairs(V0_ACTIONS) do
        if action_number >= 4 and action_number / 8 < tvb:len() and tvb():bitfield(action_number, 1) ~= 0 then
            tree:add(nearby_presence.fields["de_v0_action_" .. tostring(action_number)], tvb())
                :append_text(V0_ACTIONS_HISTORICAL_HINT[action_number] or "")
        end
    end
end

function dissect_action_v1(tvb, tree)
    for i = 0, tvb:len() - 1 do
        tree:add(nearby_presence.fields.de_v1_action, tvb(i, 1))
    end
end

function dissect_model_name(tvb, tree)
    tree:add(nearby_presence.fields.de_model_name, tvb())
end

function dissect_private_identity_v0(tvb, tree)
    local salt = tvb(0, 2)
    local status, decrypted_payload = rust_dissector:decrypt_v0(nearby_presence.prefs.credentials_directory, tvb(2):raw(),
        salt:raw())
    if status then
        local bytearray = ByteArray.new(decrypted_payload, true)
        local decrypted_tvb = bytearray:tvb("Decrypted V0 payload")
        parse_v0_data_elements(decrypted_tvb(14), tree)
    elseif decrypted_payload == "Unable to load credentials" then
        tree:add("Decryption failed. Unable to load credentials")
            :add_expert_info(nil, PI_WARN, "Help: Use Tools > Nearby Presence > Download credentials")
    elseif decrypted_payload == "No suitable credential found" then
        tree:add("Decryption failed. No suitable credential found")
            :add_expert_info(nil, PI_NOTE,
                "You may want to reload the credentials using Tools > Nearby Presence > Download credentials")
    else
        error(decrypted_payload)
    end
end

function dissect_encryption_info_v1(tvb, tree)
    tree:add(nearby_presence.fields.de_v1_encrpytion_info_scheme, tvb(0, 1))
end

-- Dissector map from the DE_TYPE to the function used to parse the DE payload. The function should
-- take 2 arguments, (tvb, tree), where `tvb` is the buffer containing the DE payload, and `tree` is
-- the [TreeItem](https://www.wireshark.org/docs/wsdg_html_chunked/lua_module_Tree.html) for this
-- DE.
local V0_DE_DISSECTORS = {
    [1] = dissect_private_identity_v0,
    [6] = dissect_action_v0,
    [0xC] = dissect_model_name,
}

local V1_DE_DISSECTORS = {
    [6] = dissect_action_v1,
    [0xC] = dissect_model_name,
    [0x10] = dissect_encryption_info_v1,
}

-- Parse the given tvb as a Varint (https://en.wikipedia.org/wiki/Variable-length_quantity)
-- Returns a pair (value, length), where value is the resulting numeric value, and length is the
-- number of bytes consumed.
-- (Note that lua represents all numeric values using doubles: https://www.lua.org/pil/2.3.html)
function parse_varint(tvb)
    local value = 0
    for i = 0, tvb:len() do
        value = bit.lshift(value, 7) + tvb(i, 1):bitfield(1, 7)
        if tvb(i, 1):bitfield(0, 1) == 0 then
            return value, i + 1
        end
    end
    error("Cannot parse varint " .. tostring(tvb))
end

-- Parse a v1 section.
--
-- `adv_header_tvb` - a `TvbRange` for the advertisement header, always 0b00100000 in practice.
-- `tvb` - a `Tvb` or `TvbRange` that spans the whole section excluding the section header.
-- `tree` - a `TreeItem` to which dissected information will be added.
function parse_v1_section(adv_header_tvb, tvb, tree, ignore_identities)
    if adv_header_tvb:uint() ~= 0x20 then
        tree:add_expert_info(PI_MALFORMED, PI_WARN,
            "Header byte for v1 should be 0b00100000. Found " .. tostring(adv_header_tvb))
    end
    local offset = 0
    local signature_bytes = 0
    while offset + signature_bytes < tvb:len() do
        local de_length = 0
        local de_header_length = 1
        local de_type = nil
        local subtree = nil
        local is_multibyte_header = tvb(offset, 1):bitfield(0, 1) ~= 0
        if not is_multibyte_header then
            de_length = tvb(offset, 1):bitfield(1, 3)
            de_header_length = 1
            de_type = tvb(offset, 1):bitfield(4, 4)
            if offset + de_length + de_header_length > tvb:len() then
                tree:add_expert_info(PI_MALFORMED, PI_ERROR, "DE length out of bounds")
                return
            end
            subtree = tree:add(tvb(offset, de_length + de_header_length),
                string.format("DE: %s", V1_DE_TYPES[de_type] or string.format("Unknown(%d)", de_type)))
            subtree:add(nearby_presence.fields.de_v1_short_length, tvb(offset, 1))
            subtree:add(nearby_presence.fields.de_v1_short_type, tvb(offset, 1))
        else
            local varint_de_type, de_type_len = parse_varint(tvb(offset + 1))
            de_type = varint_de_type
            de_header_length = de_type_len + 1
            de_length = tvb(offset, 1):bitfield(1, 7)
            if offset + de_length + de_header_length > tvb:len() then
                tree:add_expert_info(PI_MALFORMED, PI_ERROR, "DE length out of bounds")
                return
            end
            subtree = tree:add(tvb(offset, de_length + de_header_length),
                string.format("DE: %s", V1_DE_TYPES[de_type] or string.format("Unknown(%d)", de_type)))
            subtree:add(nearby_presence.fields.de_v1_long_length, tvb(offset, 1))
            subtree:add(nearby_presence.fields.de_v1_long_type, tvb(offset + 1, de_type_len), de_type)
        end
        if de_type == 0x10 and not ignore_identities then -- Encryption info
            local encryption_scheme = tvb(offset + de_header_length, 1):bitfield(1, 4);
            if encryption_scheme == 0x0 then              -- MIC
                signature_bytes = 16
                tree:add(nearby_presence.fields.section_v1_mic, tvb(tvb:len() - signature_bytes, signature_bytes))
            elseif encryption_scheme == 0x1 then -- Signature
                signature_bytes = 64
                tree:add(nearby_presence.fields.section_v1_signature, tvb(tvb:len() - signature_bytes, signature_bytes))
            else
                tree:add_expert_info(PI_MALFORMED, PI_WARN, "Unknown encryption scheme " .. encryption_scheme)
            end
        end
        local de_dissector = V1_DE_DISSECTORS[de_type]
        if de_type == 0x1 or de_type == 0x2 or de_type == 0x4 then -- Encrypted identities
            -- Special case to give it all of the remaining bytes
            subtree:add(nearby_presence.fields.de_payload,
                tvb(offset + de_header_length, tvb:len() - offset - de_header_length - signature_bytes))

            local status, result, signature_type = rust_dissector:decrypt_v1(nearby_presence.prefs.credentials_directory,
                adv_header_tvb:raw(), tvb:raw())
            if status then
                local decrypted_payload = result
                local decrypted_bytearray = ByteArray.new(decrypted_payload, true)
                decrypted_bytearray:prepend(ByteArray.new("00")) -- Make an artificial header for this section
                decrypted_bytearray:set_index(0, string.len(decrypted_payload))
                local decrypted_tree = subtree:add("Decrypted DEs")
                if signature_type == "Signature" then
                    local decrypted_tvb = decrypted_bytearray:tvb("Decrypted V1 section")
                    decrypted_tree:add(nearby_presence.fields.section_v1_metadata_key, decrypted_tvb(1, 16))
                    parse_v1_section(adv_header_tvb, decrypted_tvb(17, decrypted_tvb:len() - signature_bytes - 17),
                        decrypted_tree, true)
                    decrypted_tree:add(nearby_presence.fields.section_v1_signature,
                        decrypted_tvb(tvb:len() - signature_bytes))
                elseif signature_type == "Mic" then
                    local decrypted_tvb = decrypted_bytearray:tvb("Decrypted V1 section")
                    decrypted_tree:add(nearby_presence.fields.section_v1_metadata_key, decrypted_tvb(1, 16))
                    parse_v1_section(adv_header_tvb, decrypted_tvb(17), decrypted_tree, true)
                else
                    error("Unrecognized type: " .. tostring(signature_type))
                end
            else
                subtree:add_expert_info(PI_MALFORMED, PI_WARN, "Unable to decrypt: " .. tostring(result))
            end
            return -- No more data remaining
        elseif de_dissector ~= nil then
            de_dissector(tvb(offset + de_header_length, de_length), subtree)
        else
            if de_length > 0 then
                subtree:add(nearby_presence.fields.de_payload, tvb(offset + de_header_length, de_length))
            end
        end
        offset = offset + de_length + de_header_length
    end
end

-- Parse a repeated list of V0 data elements.
--
-- `tvb` - a `Tvb` or `TvbRange` that spans all the DEs to be parsed. i.e. the whole BLE service
--         data after the header byte, or the decrypted contents from a private identity DE.
-- `tree` - a `TreeItem` to which dissected information will be added.
function parse_v0_data_elements(tvb, subtree)
    local offset = 0
    local is_adv_b279468385 = false
    while offset < tvb:len() do
        local de_type = tvb(offset, 1):bitfield(4, 4)
        local de_length = tvb(offset, 1):bitfield(0, 4) + (DE_V0_LENGTH_OFFSET[de_type] or 0)
        local is_handling_b279468385 = false
        local is_unexpected_private_de_size = false
        if de_type == 0x1 then -- Private identity
            if offset + de_length + 1 < tvb:len() then
                if offset + de_length + 1 == tvb:len() - 1 then
                    is_handling_b279468385 = true
                    de_length = de_length + 1
                else
                    is_unexpected_private_de_size = true
                end
            end
        end
        local de_tree = subtree:add(tvb(offset, de_length + 1),
            string.format("DE: %s", V0_DE_TYPES[de_type] or string.format("Unknown(%d)", de_type)))
        if is_handling_b279468385 then
            is_adv_b279468385 = true
            de_tree:add_expert_info(PI_MALFORMED, PI_WARN,
                "b/279468385 likely hit: V0 private DE should take up the whole advertisement, but observed one extra byte.")
        elseif is_unexpected_private_de_size then
            de_tree:add_expert_info(PI_MALFORMED, PI_WARN,
                "V0 private DE should take up the whole advertisement. Additional bytes observed.")
        end
        local length_tree = de_tree:add(nearby_presence.fields.de_v0_length, tvb(offset, 1))
        if DE_V0_LENGTH_OFFSET[de_type] ~= nil then
            length_tree:append_text(string.format(" (+%d)", DE_V0_LENGTH_OFFSET[de_type]))
        end
        de_tree:add(nearby_presence.fields.de_v0_type, tvb(offset, 1))
        local de_dissector = V0_DE_DISSECTORS[de_type]
        if de_dissector ~= nil and de_length > 0 then
            de_dissector(tvb(offset + 1, de_length), de_tree)
        else
            if de_length > 0 then
                de_tree:add(nearby_presence.fields.de_payload, tvb(offset + 1, de_length))
            end
        end

        offset = offset + de_length + 1
    end
    return is_adv_b279468385
end

-- Main implementation, separated out to allow us to pcall this part, to ensure even if this fails,
-- the Rust decryption result is displayed.
function nearby_presence_dissector_impl(tvb, pinfo, subtree)
    subtree:add(nearby_presence.fields.version, tvb(0, 1))
    local header_reserved_item = subtree:add(nearby_presence.fields.header_reserved, tvb(0, 1))
    local adv_header_tvb = tvb(0, 1)
    if adv_header_tvb:bitfield(3, 5) ~= 0 then
        header_reserved_item:add_expert_info(PI_MALFORMED, PI_WARN, "Reserved bits should be all zeroes")
    end

    local version = tvb(0, 1):bitfield(0, 3);
    local is_adv_b279468385 = false
    if version == 0 then
        subtree:append_text(" v0")
        is_adv_b279468385 = parse_v0_data_elements(tvb(1), subtree)
    elseif version == 1 then
        local offset = 1
        subtree:append_text(" v1")
        while offset < tvb:len() do
            local section_length = tvb(offset, 1):uint()
            local section_tree = subtree:add(tvb(offset, section_length + 1), "Section")
            section_tree:add(nearby_presence.fields.section_v1_length, tvb(offset, 1))
            parse_v1_section(adv_header_tvb, tvb(offset + 1, section_length), section_tree)
            offset = offset + section_length + 1
        end
    else
        subtree:add_expert_info(PI_MALFORMED, PI_WARN, "Unsupported version " .. tostring(version))
    end
end

-- Controls the Wireshark prefrence page in Preferences > Protocols > NEARBY_PRESENCE
nearby_presence.prefs.description1 = Pref.statictext(
    "The Nearby Presence dissector analyzes Nearby Presence BLE packets in Wireshark, with " ..
    "decryption powered by NP Rust implementation.")
nearby_presence.prefs.description2 = Pref.statictext("Specs: go/nearby-specs-working-doc")
nearby_presence.prefs.description3 = Pref.statictext("Cheat sheet: go/nearby-specs-cheat-sheet")
nearby_presence.prefs.credentials_directory = Pref.string("Credentials directory", np_dissect.DEFAULT_CREDENTIALS_DIR,
    "Directory containing the credentials for np_dissect (compatible with np_cli)")
nearby_presence.prefs.description4 = Pref.statictext("Feedback / File a bug: http://b/new?component=1340041.")

nearby_presence.fields.version = ProtoField.uint8("nearby_presence.version", "NP Version", base.DEC,
    { [0] = "v0 Legacy", [1] = "v1 Extended" }, 0xE0)
nearby_presence.fields.header_reserved = ProtoField.new("Reserved for future use", "nearby_presence.header_reserved",
    ftypes.UINT8, nil, base.HEX, 0x1F)
nearby_presence.fields.raw_bytes = ProtoField.bytes("nearby_presence.raw_bytes", "Raw bytes", base.NONE)

nearby_presence.fields.de_v0_length = ProtoField.new("Length", "nearby_presence.de_v0.length", ftypes.UINT8, nil,
    base.DEC, 0xF0)
nearby_presence.fields.de_v0_type = ProtoField.new("Type", "nearby_presence.de_v0.type", ftypes.UINT8, V0_DE_TYPES,
    base.DEC, 0x0F)
nearby_presence.fields.de_payload = ProtoField.bytes("nearby_presence.de.payload", "Data Element payload", base.None)

nearby_presence.fields.de_v0_action_sequence_number = ProtoField.uint8("nearby_presence.de_v0.action_sequence_number",
    "Context sync sequence number", base.DEC, nil, 0xF0)
nearby_presence.fields.de_v1_action = ProtoField.uint8("nearby_presence.de_v1.action", "V1 Action", base.DEC, V1_ACTIONS)

for action_number, action_name in pairs(V0_ACTIONS) do
    nearby_presence.fields["de_v0_action_" .. tostring(action_number)] =
        ProtoField.new(
            string.format("Action: %s (%d)", action_name, action_number),
            string.format("nearby_presence.de_v0.action_%d", action_number),
            ftypes.NONE
        )
end
nearby_presence.fields.de_model_name = ProtoField.string("nearby_presence.de.model_name", "Model name", base.UNICODE)
nearby_presence.fields.de_v1_encrpytion_info_scheme = ProtoField.uint8("nearby_presence.de_v1.encryption_info.scheme",
    "Encryption scheme", base.DEC, { [0] = "MIC", [1] = "Signature" }, 0x78)
nearby_presence.fields.de_v1_short_length = ProtoField.uint8("nearby_presence.de_v1.short_length", "Length", base.Dec,
    nil, 0x70)
nearby_presence.fields.de_v1_short_type = ProtoField.uint8("nearby_presence.de_v1.short_type", "Type", base.Dec,
    V1_DE_TYPES, 0x0f)
nearby_presence.fields.de_v1_long_length = ProtoField.uint8("nearby_presence.de_v1.long_length", "Length", base.Dec, nil,
    0x7F)
nearby_presence.fields.de_v1_long_type = ProtoField.uint32("nearby_presence.de_v1.long_type", "Type", base.Dec,
    V1_DE_TYPES)
nearby_presence.fields.section_v1_metadata_key = ProtoField.bytes("nearby_presence.section_v1.metadata_key",
    "Metadata key")
nearby_presence.fields.section_v1_length = ProtoField.uint8("nearby_presence.section_v1.length", "Length", base.Dec)
nearby_presence.fields.section_v1_signature = ProtoField.bytes("nearby_presence.section_v1.signature", "Signature")
nearby_presence.fields.section_v1_mic = ProtoField.bytes("nearby_presence.section_v1.mic", "MIC tag")

-- Main entry point for the NP dissector, handling both V0 and V1 format.
-- The signature of this function must match Wireshark's definition:
--   https://www.wireshark.org/docs/wsdg_html_chunked/lua_module_Proto.html
function nearby_presence.dissector(tvb, pinfo, tree)
    pinfo.cols.protocol = nearby_presence.name
    local subtree = tree:add(nearby_presence, tvb(), "Nearby Presence")
    local impl_status, impl_err = pcall(function() nearby_presence_dissector_impl(tvb, pinfo, subtree) end)

    local status, result = rust_dissector:deserialize(nearby_presence.prefs.credentials_directory, tvb:raw())
    if status then
        local rust_tree = subtree:add("Rust deserialization result")
        for _k, line in pairs(result) do
            rust_tree:add(line)
        end
    else
        subtree:add("Rust deserialization failed: " .. tostring(result))
            :add_expert_info(nil, PI_NOTE)
    end

    if not impl_status then
        error(impl_err, 2)
    end
end

local function register_dissector()
    local ble_dis_table = DissectorTable.get("btcommon.eir_ad.entry.uuid")
    if ble_dis_table == nil then
        report_failure(
            "Unable to find dissector table for BLE service data. Please make sure you have " ..
            "Wireshark 4.1 or above. (Before Wireshark 4.1 is stable, you can download it from " ..
            "https://www.wireshark.org/download/automated/ or " ..
            "https://github.com/wireshark/wireshark/actions/workflows/ubuntu.yml)"
        )
    else
        ble_dis_table:add("fcf1", nearby_presence)
    end
end

local function init_gui()
    local function login(text_window, progress_dialog)
        text_window:append("\nOpening browser to login...\n")
        local ok, errmsg = pcall(function()
            local co = coroutine.create(function() rust_dissector:login(nearby_presence.prefs.credentials_directory) end)
            -- Unfortunately this is busy polling the coroutine, since Wireshark doesn't have any
            -- APIs to build a non-blocking run-loop with. But at least calling
            -- progress_dialog:update triggers Wireshark to handle UI events so it's not frozen.
            while coroutine.status(co) ~= 'dead' do
                if progress_dialog:stopped() then
                    break
                end
                local res, val = coroutine.resume(co)
                if not res then
                    error(val)
                    break
                end
                progress_dialog:update(0.1)
            end
        end)

        if ok then
            text_window:append("Login successful\n")
        else
            if errmsg then
                text_window:append("Error: " .. tostring(errmsg) .. "\n")
            else
                text_window:append("Error logging in\n")
            end
        end
    end

    local function download_credentials(text_window, progress_dialog)
        text_window:append("\nDownloading credentials...\n")
        local ok, errmsg = pcall(function()
            local co = coroutine.create(function() rust_dissector:pull_credentials(nearby_presence.prefs
                .credentials_directory) end)
            -- Unfortunately this is busy polling the coroutine, since Wireshark doesn't have any
            -- APIs to build a non-blocking run-loop with. But at least calling
            -- progress_dialog:update triggers Wireshark to handle UI events so it's not frozen.
            while coroutine.status(co) ~= 'dead' do
                if progress_dialog:stopped() then
                    break
                end
                local res, val = coroutine.resume(co)
                if not res then
                    error(val)
                    break
                end
                progress_dialog:update(0.1)
            end
        end)

        if ok then
            text_window:append(tostring(rust_dissector:dump_credentials(nearby_presence.prefs.credentials_directory)) ..
            "\n\n")
            text_window:append("Credentials download complete")
        else
            if errmsg then
                text_window:append("Error: " .. tostring(errmsg) .. "\n")
            else
                text_window:append("Error downloading credentials\n")
            end
        end
    end

    local function open_credentials_dialog()
        local text_window = TextWindow.new("Download Nearby Presence credentials")
        local progress_dialog = ProgDlg.new("Downloading Nearby Presence credentials")
        text_window:set_atclose(function() progress_dialog:close() end)
        text_window:add_button("Login", function() login(text_window, progress_dialog) end)
        text_window:add_button("Download credentials", function() download_credentials(text_window, progress_dialog) end)
        text_window:set("Click \"Login\" or \"Download credentials\" below\n")
    end
    register_menu("Nearby Presence/Download credentials", open_credentials_dialog, MENU_TOOLS_UNSORTED)

    local function dump_credentials()
        local text_window = TextWindow.new("Download Nearby Presence credentials")
        local status, result = rust_dissector:dump_credentials(nearby_presence.prefs.credentials_directory)
        if status then
            text_window:append(result)
        else
            text_window:append("Error: " .. result)
        end
    end
    register_menu("Nearby Presence/Show available credentials", dump_credentials, MENU_TOOLS_UNSORTED)
end

local function init()
    _G.rust_dissector = np_dissect.create()
    register_dissector()
    if gui_enabled() then
        init_gui()
    end
end

init()
