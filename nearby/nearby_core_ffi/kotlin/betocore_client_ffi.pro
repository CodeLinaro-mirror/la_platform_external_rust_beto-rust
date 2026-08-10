# UniFFI specifics
-keep class com.google.android.gms.nearby.medium.** { *; }
-keep class com.google.android.gms.nearby.betocore.** { *; }
-keep class com.google.android.gms.nearby.core.** { *; }

# JNA/Native FFI specifics
-dontwarn com.sun.jna.**
-keep class com.sun.jna.* { *; }
-keep class * extends com.sun.jna.* { *; }
-keepclassmembers class * extends com.sun.jna.* { public *; }

# Native methods
-keepclasseswithmembernames class * {
    native <methods>;
}
