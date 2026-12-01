package dev.holochain.imposter.mobile

internal object NativeBridge {
    init {
        System.loadLibrary("imposter_android_native")
    }

    external fun start(
        directory: String,
        deployment: ByteArray,
        happ: ByteArray,
        passphrase: ByteArray,
    ): String
}
