package expo.modules.appmemory

import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.os.Debug
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Coroutine
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

class AppMemoryModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("AppMemory")
    Events("warning")

    OnCreate { appContext.reactContext?.applicationContext?.registerComponentCallbacks(callbacks) }
    OnDestroy { appContext.reactContext?.applicationContext?.unregisterComponentCallbacks(callbacks) }

    // Somar as páginas do processo leva dezenas de ms: fora da tela e da fila que os outros módulos dividem.
    AsyncFunction("read") Coroutine { ->
      val context = appContext.reactContext ?: throw Exceptions.ReactContextLost()
      withContext(Dispatchers.IO) { read(context) }
    }
  }

  private fun read(context: Context): Map<String, Int?> {
    val process = Debug.MemoryInfo().also { Debug.getMemoryInfo(it) }
    val device = ActivityManager.MemoryInfo().also {
      (context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(it)
    }
    val stat = { name: String -> process.getMemoryStat("summary.$name")?.toIntOrNull()?.div(1024) }
    return mapOf(
      "used" to process.totalPss / 1024,
      "swap" to stat("total-swap"),
      "native" to stat("native-heap"),
      "java" to stat("java-heap"),
      "deviceFree" to (device.availMem / MB).toInt(),
      "total" to (device.totalMem / MB).toInt()
    )
  }

  private val callbacks = object : ComponentCallbacks2 {
    // O Android 14 deixou de mandar estes níveis; nele o aviso vem só pelo `onLowMemory`.
    @Suppress("DEPRECATION")
    override fun onTrimMemory(level: Int) {
      if (level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL) warn()
    }

    @Deprecated("Deprecated in Java")
    override fun onLowMemory() = warn()

    override fun onConfigurationChanged(newConfig: Configuration) = Unit
  }

  private fun warn() = sendEvent("warning", emptyMap<String, Any>())

  private companion object {
    const val MB = 1024L * 1024L
  }
}
