package fr.opens.causerie

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.view.View
import android.webkit.MimeTypeMap
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

class MainActivity : TauriActivity() {
  private var webView: WebView? = null

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // L'affichage va jusqu'aux bords de l'écran : on réserve la place de la barre d'état,
    // des boutons de navigation, de l'encoche et du clavier, sinon la page passe dessous.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val bars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime()
      )
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }
    // Écran recréé par le système : le partage a déjà été traité la première fois.
    if (savedInstanceState == null) receiveShare(intent)
  }

  override fun onWebViewCreate(webView: WebView) {
    this.webView = webView
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    receiveShare(intent)
  }

  /**
   * « Partager » depuis une autre application. Le texte et les fichiers sont copiés dans le
   * cache de l'application (les autorisations de lecture ne durent que le temps de cet écran),
   * puis décrits dans partage.json, écrit en dernier : la page le lit par la commande share_take.
   */
  private fun receiveShare(intent: Intent?) {
    val action = intent?.action ?: return
    if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return
    // Application rouverte depuis les applications récentes : ce partage est ancien.
    if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return

    val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
      ?: intent.getStringExtra(Intent.EXTRA_SUBJECT) ?: ""
    val uris = ArrayList<Uri>()
    if (action == Intent.ACTION_SEND) {
      streamOf(intent)?.let { uris.add(it) }
    } else {
      streamsOf(intent)?.let { uris.addAll(it) }
    }
    Log.i(TAG, "partage reçu : ${text.length} caractères, ${uris.size} fichier(s)")
    intent.action = Intent.ACTION_MAIN

    thread {
      val dir = File(cacheDir, "partage")
      dir.deleteRecursively()
      dir.mkdirs()
      val files = JSONArray()
      var skipped = 0
      uris.take(MAX_FILES).forEachIndexed { i, uri ->
        try {
          val name = nameOf(uri, i)
          val stored = "$i-" + name.replace(Regex("[^\\p{L}\\p{N}._ -]"), "_").takeLast(80)
          val target = File(dir, stored)
          val input = contentResolver.openInputStream(uri) ?: throw IllegalStateException("flux fermé")
          input.use { source -> target.outputStream().use { source.copyTo(it) } }
          files.put(
            JSONObject().put("stored", stored).put("name", name)
              .put("mime", contentResolver.getType(uri) ?: "application/octet-stream")
              .put("size", target.length())
          )
        } catch (e: Exception) {
          skipped++
          Log.w(TAG, "partage : fichier $uri illisible : $e")
        }
      }
      skipped += maxOf(0, uris.size - MAX_FILES)
      if (text.isEmpty() && files.length() == 0 && skipped == 0) {
        Log.w(TAG, "partage vide : rien à transmettre")
        return@thread
      }
      val manifest = JSONObject().put("text", text).put("files", files).put("skipped", skipped)
      val tmp = File(dir, "partage.tmp")
      tmp.writeText(manifest.toString())
      tmp.renameTo(File(dir, "partage.json"))
      Log.i(TAG, "partage prêt : ${files.length()} fichier(s), $skipped écarté(s)")
      // Application déjà ouverte : on prévient la page. Sinon elle regarde à son démarrage.
      runOnUiThread {
        webView?.evaluateJavascript("window.dispatchEvent(new Event('causerie:partage'))", null)
      }
    }
  }

  @Suppress("DEPRECATION")
  private fun streamOf(intent: Intent): Uri? =
    if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
    else intent.getParcelableExtra(Intent.EXTRA_STREAM)

  @Suppress("DEPRECATION")
  private fun streamsOf(intent: Intent): List<Uri>? =
    if (Build.VERSION.SDK_INT >= 33) intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
    else intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)

  /** Nom d'origine du fichier ; à défaut, un nom construit d'après son type. */
  private fun nameOf(uri: Uri, index: Int): String {
    var name: String? = null
    try {
      contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) name = c.getString(0)
      }
    } catch (e: Exception) {
      Log.d(TAG, "partage : pas de nom pour $uri : $e")
    }
    if (name.isNullOrBlank()) name = uri.lastPathSegment?.substringAfterLast('/')
    if (name.isNullOrBlank()) name = "fichier-${index + 1}"
    if (!name!!.contains('.')) {
      MimeTypeMap.getSingleton().getExtensionFromMimeType(contentResolver.getType(uri))?.let { name = "$name.$it" }
    }
    return name!!
  }

  companion object {
    private const val TAG = "Causerie"
    private const val MAX_FILES = 20
  }
}
