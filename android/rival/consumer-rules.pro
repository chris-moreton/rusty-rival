# Rusty Rival: the native library calls these by name through JNI, so R8 must
# keep the classes, their native methods and RivalEngine$Job.complete.
-keep class com.netsensia.rivalchess.api.RivalEngine { *; }
-keep class com.netsensia.rivalchess.api.RivalEngine$Job { *; }
-keep class com.netsensia.rivalchess.book.PolyglotBook { *; }
-keep class com.netsensia.rivalchess.engine.rating.PlayerRating { *; }
-keepclasseswithmembernames class * { native <methods>; }
