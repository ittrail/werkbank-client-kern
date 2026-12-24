package at.ittrail.werkbank.kern

import android.content.Context

/**
 * Einmal je Prozess aufrufen, bevor der erste [Client] entsteht, am besten in Application.onCreate:
 * Zertifikate der Proxys prüft der Kern mit den Mitteln von Android, und dafür braucht er den Context.
 */
object Kern {
    init { System.loadLibrary("werkbank_kern") }

    fun init(context: Context) = start(context.applicationContext ?: context)

    @JvmStatic private external fun start(context: Context)
}
