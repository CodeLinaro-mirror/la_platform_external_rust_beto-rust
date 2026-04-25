#!/bin/bash
# Copyright 2022 Google LLC
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#      http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

SCRIPT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" && pwd )"
APK_DEST_PATH=apk/android_bluetooth_proxy.apk
APK_SRC_PATH=build/outputs/apk/debug/android-debug.apk

cd $SCRIPT_DIR
echo "Rebuilding snippet..."
/bin/bash ./gradlew assembleDebug
echo "Copying built apk to apk/"
cp $APK_SRC_PATH $APK_DEST_PATH
