# JNA finds these classes and their members by name from native code.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**
# The UniFFI bindings call the Rust core through JNA. The plugin also
# reports the error class names to the web UI.
-keep class fi.opendefence.nativeplugin.core.** { *; }
