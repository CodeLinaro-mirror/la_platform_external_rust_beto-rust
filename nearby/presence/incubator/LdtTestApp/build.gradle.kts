/*
 * Copyright 2022 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

buildscript {
    dependencies {
        classpath("org.mozilla.rust-android-gradle:plugin:0.9.3")
    }
}

plugins {
    id("com.android.application") version "8.0.0"
    kotlin("android") version "1.8.0"
    id("org.mozilla.rust-android-gradle.rust-android") version "0.9.3"
}

cargo {
    module = "../../ldt_np_jni"
    libname = "ldt_np_jni"
    targets = listOf("arm64")
    targetDirectory = "../../../target"
    pythonCommand = "python3"
}

android {
    namespace = "com.google.nearby.ldttestapp"
    compileSdk = 33
    buildToolsVersion = "30.0.3"
    ndkVersion = "25.2.9519653"

    buildTypes {
        debug {
            packaging {
                jniLibs.keepDebugSymbols.add("**/*.so")
            }
        }
    }

    sourceSets.getByName("main") {
        kotlin.setSrcDirs(listOf("src"))
        res.setSrcDirs(listOf("res"))
        manifest.srcFile("AndroidManifest.xml")
    }

    defaultConfig {
        applicationId = "com.google.nearby.ldttestapp"
        minSdk = 26
        targetSdk = 33
    }

    compileOptions {
        sourceCompatibility(JavaVersion.VERSION_1_8)
        targetCompatibility(JavaVersion.VERSION_1_8)
    }
    kotlinOptions {
        jvmTarget = "1.8"
    }
}

dependencies {
    implementation("com.google.android.gms.nearby.presence.hazmat:LdtNpJni:+")
}

tasks.whenTaskAdded {
    if (name == "javaPreCompileDebug" || name == "javaPreCompileRelease") {
        dependsOn("cargoBuild")
    }
}
