package dev.holochain.imposter.mobile

import android.app.Activity
import android.os.Bundle
import android.view.View
import android.widget.ScrollView
import android.widget.TextView
import java.io.File
import java.util.concurrent.Executors
import org.json.JSONObject

class MainActivity : Activity() {
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val output = TextView(this).apply {
            text = "Starting the Imposter native runtime…"
            textSize = 18f
            setTextIsSelectable(true)
            setPadding(28, 44, 28, 28)
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        setContentView(ScrollView(this).apply { addView(output) })
        val app = applicationContext
        executor.execute {
            val status = try {
                val manifest = app.assets.open("deployment.json").use { it.readBytes() }
                val bundle = app.assets.open("imposter-browser-poc.happ").use { it.readBytes() }
                val secret = PassphraseStore(app).getOrCreate()
                try {
                    val result = JSONObject(NativeBridge.start(
                        File(app.filesDir, "conductor").absolutePath, manifest, bundle, secret
                    ))
                    if (result.getBoolean("ok")) {
                        val runtime = result.getJSONObject("runtime")
                        val identity = if (runtime.getBoolean("resumed")) "Restored" else "Created"
                        "Verified hApp installed\nLocal Wasmi ping passed\nOffline compatibility probe\n\n" +
                            "$identity agent\n${runtime.getString("agent")}\n\n" +
                            "DNA\n${runtime.getString("dna")}\n\n" +
                            "Host\n${runtime.getString("host")}"
                    } else {
                        result.getString("error")
                    }
                } finally {
                    secret.fill(0)
                }
            } catch (error: Exception) {
                "Runtime unavailable\n${error.message}"
            } catch (error: LinkageError) {
                "Native library unavailable\n${error.message}"
            }
            runOnUiThread { if (!isDestroyed) output.text = status }
        }
    }

    companion object {
        private val executor = Executors.newSingleThreadExecutor()
    }
}
