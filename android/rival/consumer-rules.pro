# Rusty Rival: the native library calls these by name through JNI, and the Java
# code turns native strings into enums with valueOf, so R8 must keep them. These
# rules do not rely on the app's own default ProGuard file.
-keep class com.netsensia.rivalchess.api.RivalEngine { *; }
-keep class com.netsensia.rivalchess.api.RivalEngine$Job { *; }
-keep class com.netsensia.rivalchess.book.PolyglotBook { *; }
-keep class com.netsensia.rivalchess.engine.rating.PlayerRating { *; }
-keepclasseswithmembernames class com.netsensia.rivalchess.** { native <methods>; }
-keepclassmembers enum com.netsensia.rivalchess.** {
    public static **[] values();
    public static ** valueOf(java.lang.String);
}
