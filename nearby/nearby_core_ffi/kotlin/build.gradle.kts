/*
 * Copyright 2025 Google LLC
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

import javax.inject.Inject
import org.gradle.api.DefaultTask
import org.gradle.api.file.FileSystemOperations
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations

plugins {
  id("com.android.library")
  id("org.jetbrains.kotlin.android")
}

android {
  namespace = "com.google.android.gms.nearby.betocore"
  compileSdk = 36

  defaultConfig {
    minSdk = 24
    testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
  }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_1_8
    targetCompatibility = JavaVersion.VERSION_1_8
  }

  kotlinOptions { jvmTarget = "1.8" }

  sourceSets { getByName("main") { jniLibs.srcDirs("src/main/jniLibs") } }
}

dependencies {
  implementation("net.java.dev.jna:jna:5.17.0@aar")
  implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.7.3")
  implementation("androidx.annotation:annotation:1.7.0")
  implementation("androidx.core:core-ktx:1.13.0")

  androidTestImplementation("androidx.test.ext:junit:1.1.5")
  androidTestImplementation("androidx.test:runner:1.5.2")
  androidTestImplementation("com.google.truth:truth:1.1.3")
  androidTestImplementation("junit:junit:4.13.2")
}

abstract class BuildRustAndPackageLibsTask
@Inject
constructor(
  private val execOperations: ExecOperations,
  private val fileSystemOperations: FileSystemOperations,
) : DefaultTask() {
  @TaskAction
  fun execute() {
    // A map of Android ABIs to Rust targets
    val targets =
      mapOf(
        "arm64-v8a" to "aarch64-linux-android",
        "armeabi-v7a" to "armv7-linux-androideabi",
        "x86_64" to "x86_64-linux-android",
      )
    val buildType = "debug" // Or "release"

    val ndkPath =
      System.getenv("ANDROID_NDK_HOME")
        ?: project.extensions
          .getByType(com.android.build.gradle.LibraryExtension::class.java)
          .ndkDirectory
          .absolutePath

    val osName = System.getProperty("os.name").lowercase()
    val hostPlatform =
      when {
        osName.contains("mac") || osName.contains("darwin") -> "darwin-x86_64"
        osName.contains("linux") -> "linux-x86_64"
        osName.contains("win") -> "windows-x86_64"
        else -> "linux-x86_64"
      }
    val libClangPath = "$ndkPath/toolchains/llvm/prebuilt/$hostPlatform/lib"

    execOperations.exec {
      workingDir = project.file("..")
      commandLine =
        listOf(
          "cargo",
          "ndk",
          "-t",
          "arm64-v8a",
          "-t",
          "armeabi-v7a",
          "-t",
          "x86_64",
          "build",
          "--no-default-features",
        )
      environment("PATH", System.getenv("PATH"))
      environment("ANDROID_NDK_HOME", ndkPath)
      environment("LIBCLANG_PATH", libClangPath)
    }

    targets.forEach { (abi, rustTarget) ->
      // Copy the .so file to the jniLibs directory
      fileSystemOperations.copy {
        from("../../target/$rustTarget/$buildType/libbetocore.so")
        into("src/main/jniLibs/$abi")
      }
    }
  }
}

abstract class GenerateKotlinBindingsTask
@Inject
constructor(
  private val execOperations: ExecOperations,
  private val fileSystemOperations: FileSystemOperations,
) : DefaultTask() {
  @TaskAction
  fun execute() {
    val outputDir = project.file("src/main/kotlin")
    fileSystemOperations.delete {
      delete(outputDir.walkTopDown().filter { it.isDirectory && it.name == "ffi" }.toList())
    }

    val ndkPath =
      System.getenv("ANDROID_NDK_HOME")
        ?: project.extensions
          .getByType(com.android.build.gradle.LibraryExtension::class.java)
          .ndkDirectory
          .absolutePath
    val osName = System.getProperty("os.name").lowercase()
    val hostPlatform =
      when {
        osName.contains("mac") || osName.contains("darwin") -> "darwin-x86_64"
        osName.contains("linux") -> "linux-x86_64"
        osName.contains("win") -> "windows-x86_64"
        else -> "linux-x86_64"
      }
    val libClangPath = "$ndkPath/toolchains/llvm/prebuilt/$hostPlatform/lib"
    execOperations.exec {
      workingDir = project.file("../..")
      commandLine =
        listOf(
          "cargo",
          "run",
          "-p",
          "uniffi_bindgen@0.1.0",
          "generate",
          "--library",
          "target/aarch64-linux-android/debug/libbetocore.so",
          "--language",
          "kotlin",
          "--out-dir",
          "nearby_core_ffi/kotlin/src/main/kotlin",
        )
      environment("PATH", System.getenv("PATH"))
      environment("ANDROID_NDK_HOME", ndkPath)
      environment("LIBCLANG_PATH", libClangPath)
    }
  }
}

tasks.register<BuildRustAndPackageLibsTask>("buildRustAndPackageLibs")

tasks.register<GenerateKotlinBindingsTask>("generateKotlinBindings") {
  dependsOn("buildRustAndPackageLibs")
}

tasks.named("preBuild").get().dependsOn("generateKotlinBindings")
