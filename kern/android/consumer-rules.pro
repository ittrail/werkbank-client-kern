# JNA findet Klassen und Felder über ihre Namen, der Kern ruft die Rückrufe ebenso
-dontwarn java.awt.**
-keep class com.sun.jna.** { *; }
-keep class * extends com.sun.jna.** { *; }
-keep class at.ittrail.werkbank.kern.** { *; }
# Den ruft rustls-platform-verifier aus Rust, für R8 sieht er deshalb unbenutzt aus
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }
