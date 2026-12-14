// Reads the NAS share over SMB for the Rust side (walk, head, read, isDir, exists) and opens movies in VLC.
// jcifs-ng speaks SMB1 and SMB2, so older NAS boxes (e.g. ZyXEL NSA325) work too.
// The CI copies this file into the generated Android project (src-tauri/gen/android).
// Never deletes or overwrites a file: `write` only creates NEW files (e.g. a downloaded subtitle), `rename`
// refuses taken names (Organize, _Duplicates, _Junk), `rmdirEmpty` removes only EMPTY folders (Undo).
// The one exception is the app's own shared watched-marks file (`put`, refuses every other name).
// Passwords are only kept in memory, never logged.
package com.vst007.videoorganizer

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.util.Base64
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import jcifs.CIFSContext
import jcifs.config.PropertyConfiguration
import jcifs.context.BaseContext
import jcifs.smb.NtlmPasswordAuthenticator
import jcifs.smb.SmbFile
import jcifs.smb.SmbRandomAccessFile
import java.util.Properties
import java.util.concurrent.Executors

@InvokeArg
class NasArgs {
  var path: String = ""
  var user: String = ""
  var pass: String = ""
  var n: Int = 0
  var off: Long = 0
  var data: String = ""
}

@InvokeArg
class PlayArgs {
  var url: String = ""
}

/** The only file `put` may replace (must match vo_core::watched::FILE). */
const val APP_FILE = ".videoorganizer-watched.json"

@TauriPlugin
class NasPlugin(private val activity: Activity) : Plugin(activity) {
  private val pool = Executors.newFixedThreadPool(4)

  /** Android 16/17 can block the home network until the user allows "nearby devices / local network". */
  override fun load(webView: WebView) {
    val want = ArrayList<String>()
    if (Build.VERSION.SDK_INT >= 37) want.add("android.permission.ACCESS_LOCAL_NETWORK")
    val missing = want.filter { activity.checkSelfPermission(it) != android.content.pm.PackageManager.PERMISSION_GRANTED }
    if (missing.isNotEmpty()) activity.requestPermissions(missing.toTypedArray(), 4711)
  }
  private var ctx: CIFSContext? = null
  private var ctxKey = ""

  @Synchronized
  private fun context(user: String, pass: String): CIFSContext {
    val key = user + "\u0000" + pass
    val have = ctx
    if (have != null && key == ctxKey) return have
    val p = Properties()
    p.setProperty("jcifs.smb.client.minVersion", "SMB1")
    p.setProperty("jcifs.smb.client.maxVersion", "SMB210")
    p.setProperty("jcifs.smb.client.responseTimeout", "30000")
    p.setProperty("jcifs.smb.client.soTimeout", "35000")
    p.setProperty("jcifs.smb.client.connTimeout", "5000")
    p.setProperty("jcifs.resolveOrder", "DNS,BCAST")
    // old NAS boxes (Samba 3.x): no DFS lookups, no enforced signing for guest sessions
    p.setProperty("jcifs.smb.client.dfs.disabled", "true")
    p.setProperty("jcifs.smb.client.ipcSigningEnforced", "false")
    p.setProperty("jcifs.smb.client.signingPreferred", "false")
    val base = BaseContext(PropertyConfiguration(p))
    val c: CIFSContext = if (user.isEmpty()) base.withGuestCrendentials()
      else base.withCredentials(NtlmPasswordAuthenticator("", user, pass))
    ctx = c
    ctxKey = key
    return c
  }

  /** Hosts that only answer on the old NetBIOS port 139 (e.g. ZyXEL NSA325 stock firmware). */
  private val port139 = java.util.Collections.synchronizedSet(HashSet<String>())

  private fun connectFailed(e: Throwable): Boolean {
    var t: Throwable? = e
    while (t != null) {
      if (t is java.net.SocketTimeoutException || t is java.net.ConnectException || t is java.net.NoRouteToHostException) return true
      t = t.cause
    }
    return false
  }

  /** Runs `body` with the host part of the URL: port 445 first, then 139 (remembered for next time). */
  private fun <T> onHost(path: String, body: (String) -> T): T {
    val host = path.split('/').firstOrNull { it.isNotEmpty() } ?: throw Exception("Use \\\\NAS-address\\share\\folder in Settings.")
    if (port139.contains(host)) return body("$host:139")
    try {
      return body(host)
    } catch (e: Exception) {
      if (!connectFailed(e)) throw e
      val r = body("$host:139")
      port139.add(host)
      return r
    }
  }

  /** "/host/share/a/b" -> SmbFile, built part by part so names with spaces or # stay as they are. */
  private fun file(c: CIFSContext, path: String, dir: Boolean, host: String): SmbFile {
    val parts = path.split('/').filter { it.isNotEmpty() }
    if (parts.size < 2) throw Exception("Use \\\\NAS-address\\share\\folder in Settings.")
    var f = SmbFile("smb://" + host + "/", c)
    for (i in 1 until parts.size) {
      val last = i == parts.size - 1
      f = SmbFile(f, if (!last || dir) parts[i] + "/" else parts[i])
    }
    return f
  }

  private fun walkInto(dir: SmbFile, rel: String, out: JSArray, depth: Int) {
    for (ch in dir.listFiles()) {
      val name = ch.name.trimEnd('/')
      if (ch.isDirectory) {
        if (name == "_Duplicates" || name == "_Junk" || depth > 12) continue
        walkInto(ch, "$rel$name/", out, depth + 1)
      } else {
        val o = JSObject()
        o.put("p", rel + name)
        o.put("s", ch.length())
        o.put("m", ch.lastModified() / 1000)
        out.put(o)
      }
    }
  }

  private fun message(e: Throwable): String {
    var t: Throwable? = e
    val all = StringBuilder()
    var root: Throwable = e
    while (t != null) { all.append(t.toString()).append(' '); root = t; t = t.cause }
    val s = all.toString()
    return friendly(s, e) + "\n(Details: " + root.toString().take(300) + ")"
  }

  private fun friendly(s: String, e: Throwable): String {
    return when {
      s.contains("Logon failure", true) || s.contains("LOGON_FAILURE") -> "The NAS refused the user name or password (Settings)."
      s.contains("ConnectException") || s.contains("SocketTimeout") || s.contains("Failed to connect") || s.contains("NoRouteToHost") ->
        "Cannot reach the NAS. Is the phone on the home Wi-Fi?"
      s.contains("Access is denied", true) || s.contains("ACCESS_DENIED") -> "The NAS says access is denied. Guest access may not be allowed to change files: enter your NAS user name and password in Settings."
      s.contains("OBJECT_NAME_COLLISION") || s.contains("already exists", true) -> e.message ?: "The file already exists. Nothing was changed."
      s.contains("cannot find", true) || s.contains("NAME_NOT_FOUND") || s.contains("BAD_NETWORK_NAME") -> "Folder not found on the NAS. Check the path in Settings."
      else -> e.message ?: e.toString()
    }
  }

  private fun work(invoke: Invoke, body: (NasArgs) -> JSObject) {
    val a = invoke.parseArgs(NasArgs::class.java)
    pool.execute {
      try {
        invoke.resolve(body(a))
      } catch (e: Throwable) {
        invoke.reject(message(e))
      }
    }
  }

  @Command
  fun walk(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val root = file(context(a.user, a.pass), a.path, true, h)
      if (!root.exists()) throw Exception("Folder not found on the NAS: " + a.path)
      val out = JSArray()
      walkInto(root, "", out, 0)
      JSObject().put("files", out)
    }
  }

  @Command
  fun isDir(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, true, h)
      JSObject().put("ok", f.exists() && f.isDirectory)
    }
  }

  @Command
  fun head(invoke: Invoke) = work(invoke) { a ->
    val f = onHost(a.path) { h -> file(context(a.user, a.pass), a.path, false, h).also { it.exists() } }
    val buf = ByteArray(a.n.coerceIn(0, 1 shl 20))
    var got = 0
    f.openInputStream().use { s ->
      while (got < buf.size) {
        val r = s.read(buf, got, buf.size - got)
        if (r <= 0) break
        got += r
      }
    }
    JSObject().put("data", Base64.encodeToString(buf, 0, got, Base64.NO_WRAP))
  }

  /** Up to n bytes from byte `off` (mkv headers; SeekHead can point further into the file). */
  @Command
  fun read(invoke: Invoke) = work(invoke) { a ->
    val buf = ByteArray(a.n.coerceIn(0, 1 shl 20))
    var got = 0
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, false, h)
      SmbRandomAccessFile(f, "r").use { r ->
        if (a.off < r.length()) {
          r.seek(a.off)
          while (got < buf.size) {
            val n = r.read(buf, got, buf.size - got)
            if (n <= 0) break
            got += n
          }
        }
      }
    }
    JSObject().put("data", Base64.encodeToString(buf, 0, got, Base64.NO_WRAP))
  }

  @Command
  fun exists(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h -> JSObject().put("ok", file(context(a.user, a.pass), a.path, false, h).exists()) }
  }

  /** Creates a NEW file with the given bytes. Refuses when the name is taken (never overwrites). */
  @Command
  fun write(invoke: Invoke) = work(invoke) { a ->
    val bytes = Base64.decode(a.data, Base64.DEFAULT)
    if (bytes.size > 8 shl 20) throw Exception("File too big.")
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, false, h)
      if (f.exists()) throw Exception(f.name + " already exists on the NAS. Nothing was changed.")
      f.createNewFile() // SMB "create only": fails if another app made the file meanwhile
      f.openOutputStream(true).use { it.write(bytes) }
    }
    JSObject().put("ok", true)
  }

  @Command
  fun isFile(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, false, h)
      JSObject().put("ok", f.exists() && f.isFile)
    }
  }

  /** Renames/moves `path` to `data` (same share). Refuses a taken name; a change of letter case only is fine. */
  @Command
  fun rename(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val c = context(a.user, a.pass)
      val probe = file(c, a.path, false, h)
      if (!probe.exists()) throw Exception("Not found any more: " + a.path)
      val dir = probe.isDirectory
      val from = file(c, a.path, dir, h)
      val to = file(c, a.data, dir, h)
      if (!a.path.equals(a.data, ignoreCase = true) && to.exists()) throw Exception(a.data + " already exists")
      from.renameTo(to, false)
    }
    JSObject().put("ok", true)
  }

  @Command
  fun mkdirs(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, true, h)
      if (!f.exists()) f.mkdirs()
    }
    JSObject().put("ok", true)
  }

  /** Removes a folder only when it is empty (Undo tidies folders that Organize made). */
  @Command
  fun rmdirEmpty(invoke: Invoke) = work(invoke) { a ->
    val ok = onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, true, h)
      if (f.exists() && f.isDirectory && f.list().isEmpty()) { f.delete(); true } else false
    }
    JSObject().put("ok", ok)
  }

  /** A whole small file: {found:false} when it does not exist; errors (e.g. NAS offline) are rejected. */
  @Command
  fun readFile(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, false, h)
      if (!f.exists()) JSObject().put("found", false).put("data", "")
      else {
        if (f.length() > 4 shl 20) throw Exception(f.name + " is too big.")
        val b = f.openInputStream().use { it.readBytes() }
        JSObject().put("found", true).put("data", Base64.encodeToString(b, Base64.NO_WRAP))
      }
    }
  }

  /** Replaces the app's own watched-marks file. Any other name is refused. */
  @Command
  fun put(invoke: Invoke) = work(invoke) { a ->
    if (!a.path.endsWith("/" + APP_FILE)) throw Exception("Not an app file.")
    val bytes = Base64.decode(a.data, Base64.DEFAULT)
    onHost(a.path) { h ->
      val f = file(context(a.user, a.pass), a.path, false, h)
      f.openOutputStream(false).use { it.write(bytes) }
    }
    JSObject().put("ok", true)
  }

  /** Devices on the phone's Wi-Fi network that answer on the SMB ports (445 or 139). */
  @Command
  fun hosts(invoke: Invoke) {
    pool.execute {
      try {
        val cm = activity.getSystemService(android.net.ConnectivityManager::class.java)
        val lp = cm.getLinkProperties(cm.activeNetwork) ?: throw Exception("No network. Is the phone on the home Wi-Fi?")
        val la = lp.linkAddresses.firstOrNull { it.address is java.net.Inet4Address && !it.address.isLoopbackAddress }
          ?: throw Exception("No home network address. Is the phone on the home Wi-Fi?")
        val me = la.address.hostAddress ?: ""
        val prefix = me.substringBeforeLast('.')
        val scan = Executors.newFixedThreadPool(48)
        val found = java.util.Collections.synchronizedList(ArrayList<Int>())
        val jobs = (1..254).map { i ->
          scan.submit {
            val ip = "$prefix.$i"
            if (ip != me && (open(ip, 445) || open(ip, 139))) found.add(i)
          }
        }
        jobs.forEach { runCatching { it.get() } }
        scan.shutdown()
        val out = JSArray()
        for (i in found.sorted()) out.put("$prefix.$i")
        invoke.resolve(JSObject().put("hosts", out).put("me", me))
      } catch (e: Throwable) {
        invoke.reject(message(e))
      }
    }
  }

  private fun open(ip: String, port: Int): Boolean = try {
    java.net.Socket().use { it.connect(java.net.InetSocketAddress(ip, port), 400) }
    true
  } catch (e: Exception) { false }

  /** "/host" -> its shares; "/host/share/..." -> its sub-folders. Folders only, names sorted. */
  @Command
  fun list(invoke: Invoke) = work(invoke) { a ->
    onHost(a.path) { h ->
      val c = context(a.user, a.pass)
      val parts = a.path.split('/').filter { it.isNotEmpty() }
      val dir = if (parts.size < 2) SmbFile("smb://$h/", c) else file(c, a.path, true, h)
      val names = dir.listFiles()
        .filter { parts.size < 2 || it.isDirectory }
        .map { it.name.trimEnd('/') }
        .filter { it.isNotEmpty() && !it.endsWith("$") }
        .sortedBy { it.lowercase() }
      val out = JSArray()
      names.forEach { out.put(it) }
      JSObject().put("names", out)
    }
  }

  @Command
  fun play(invoke: Invoke) {
    val a = invoke.parseArgs(PlayArgs::class.java)
    activity.runOnUiThread {
      val i = Intent(Intent.ACTION_VIEW)
        .setDataAndType(Uri.parse(a.url), "video/*")
        .setPackage("org.videolan.vlc")
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      try {
        activity.startActivity(i)
        invoke.resolve()
      } catch (e: ActivityNotFoundException) {
        invoke.reject("VLC is not installed. Install \"VLC for Android\" from Google Play.")
      }
    }
  }
}
