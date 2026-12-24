// Benutzt die erzeugte Kotlin-Bindung wie eine App, hier in einer gewöhnlichen JVM. Aufruf über probe/kotlin.sh auf dem Mac.
import at.ittrail.werkbank.kern.*
import kotlinx.coroutines.*
import java.io.File
import java.net.HttpURLConnection
import java.net.URI
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import kotlin.system.exitProcess

var failed = 0
fun check(ok: Boolean, what: String) { if (!ok) failed++; println(if (ok) "  ja   $what" else "  NEIN $what") }

class Ears : Watcher {
    val parts = CopyOnWriteArrayList<List<Part>>()
    override fun changed(parts: List<Part>) { this.parts += parts }
    override fun message(kind: MessageKind, phrase: Phrase) {}
    val lost = CopyOnWriteArrayList<Unsent>()
    override fun unsent(lost: Unsent) { this.lost += lost }
}
class Screen : TermSink {
    private val sb = StringBuffer()
    val sizes = CopyOnWriteArrayList<String>(); val resets = AtomicInteger(); @Volatile var over = false; @Volatile var order = ""
    val text get() = sb.toString()
    override fun reset() { resets.incrementAndGet(); order += "R"; sb.setLength(0) }
    override fun resumed() { order += "W" }
    override fun caughtUp() { order += "C" }
    override fun data(bytes: ByteArray) { sb.append(String(bytes, Charsets.UTF_8)) }
    override fun size(cols: UShort, rows: UShort, mine: Boolean, by: String) { sizes += "${cols}x$rows $mine $by" }
    override fun ended(code: Int) { over = true }
    override fun away() { order += "A" }
}
/** Schlüssel wie im Keystore, nur in Software */
class Safe : Identity, Vault {
    private val pair = java.security.KeyPairGenerator.getInstance("EC").apply { initialize(java.security.spec.ECGenParameterSpec("secp256r1")) }.generateKeyPair()
    @Volatile var locked = false
    override fun publicKey(): ByteArray = pair.public.encoded
    override fun sign(data: ByteArray): ByteArray = java.security.Signature.getInstance("SHA256withECDSA").run { initSign(pair.private); update(data); sign() }
    override fun cacheKey(): ByteArray { if (locked) throw KeyException.Locked(); return ByteArray(32) { 7 } }
}
/** Echter Proxy und echte Werkbank aus pruefung/, auf 127.0.0.1. ask führt drüben JavaScript aus */
class Other {
    private val p = ProcessBuilder("node", "target/gegenseite.mjs").redirectError(ProcessBuilder.Redirect.INHERIT).start()
    private val to = p.outputStream.bufferedWriter(); private val from = p.inputStream.bufferedReader()
    suspend fun ask(js: String): String = withContext(Dispatchers.IO) {
        to.write("{\"n\":1,\"js\":\"$js\"}\n"); to.flush()
        val line = from.readLine() ?: ""
        Regex("\"e\":\"([^\"]*)").find(line)?.let { println("  drüben: ${it.groupValues[1]}") }
        Regex("\"v\":\"([^\"]*)").find(line)?.groupValues?.get(1) ?: ""
    }
    fun end() { to.close(); p.waitFor() }
}
suspend fun until(seconds: Int = 8, yes: () -> Boolean): Boolean { repeat(seconds * 50) { if (yes()) return true; delay(20) }; return yes() }
suspend fun key(f: suspend () -> Unit): String = try { f(); "" } catch (e: Fail.Failed) { e.phrase.key }
fun ms(f: () -> Unit): Double = (0 until 40).map { val t = System.nanoTime(); f(); (System.nanoTime() - t) / 1e6 }.sorted()[20]

fun main(): Unit = runBlocking(Dispatchers.Default) {
    val cache = File(System.getProperty("java.io.tmpdir"), "wb-probe-${System.nanoTime()}").path
    val c = Client.demo("en", "voll", cache, Ears()); c.start()
    val board = c.board(null, 200u)
    val ask = board.needs[0]
    check(board.needs.size == 2 && ask.state == SessionState.WAITING_PERMISSION, "Tafel: ${ask.title}")

    val s = Screen(); val term = c.attach(ask.ptyId!!, s, false)
    check(until { "Do you want to proceed?" in s.text }, "Terminal zeigt die Frage, Größe ${s.sizes.firstOrNull()}")
    val office = c.projects().first { it.root == "/srv/vehicle-fleet" }
    check(until { s.order == "RC" } && c.osOf(ask.ptyId!!) == Os.WINDOWS && c.osOf(office.id) == Os.LINUX, "Ende des Verlaufs und Betriebssystem")
    term.resize(60u, 20u); term.write("1".toByteArray())
    check(until { s.sizes.last().startsWith("60x20 true") && "sample page is ready" in s.text }, "Tippen übernimmt die Größe, es geht weiter")
    term.sendPrompt("Line one\nline two")
    check(until { "This is sample data" in s.text }, "Antwortet auf eine Nachricht")
    term.sendPrompt("Two permissions, please")
    check(until { c.session(ask.id)?.state == SessionState.WAITING_PERMISSION }, "Fragt noch einmal")
    val asked = System.nanoTime(); val firstYes = term.answer("1".toByteArray())
    check(firstYes && "npm run send" in s.text && System.nanoTime() - asked > 1_700_000_000 && c.session(ask.id)?.state == SessionState.WAITING_PERMISSION, "Eine Antwort kehrt erst mit der zweiten Frage zurück")
    check(term.answer("1".toByteArray()), "Dann geht die nächste")
    check(until { c.session(ask.id)?.state == SessionState.READY }, "Danach ist sie fertig")
    check(c.history(ask.id, null).turns.any { it.by == Author.YOU && it.text == "Line one\nline two" }, "Steht im Verlauf")
    term.detach(); term.close()

    val picture = c.assets(ask.projectId).first { it.kind == AssetKind.IMAGE }
    check(File(c.file(FileKind.THUMB, picture.id, null)).length() > 1000, "Vorschaubild")
    val meet = c.meetings(ask.projectId)[0]
    val http = URI(c.mediaUrl(FileKind.MEETING, meet.id, meet.videos[0].file)).toURL().openConnection() as HttpURLConnection
    http.setRequestProperty("Range", "bytes=-500")
    check(http.responseCode == 206 && http.inputStream.readBytes().size == 500, "Film in Stücken")
    val view = c.projects().first { it.level == Level.VIEW && !it.offline }
    check(key { c.openShell(view.id, "", null, 80u, 24u) } == "remote.errRight", "Fehler trägt seinen Satz")
    val job = launch { c.search("a") }; delay(5); job.cancelAndJoin()
    check(job.isCancelled, "Abbrechen einer Koroutine hängt nicht")

    val ears = Ears(); val gone = Client.demo("en", "offline", cache, ears); gone.start()
    // Das Terminal war schon offen, als die Leitung ging: Seine Kennung kommt aus der Szene mit Leitung
    val mute = Screen(); val far0 = gone.attach(ask.ptyId!!, mute, false)
    far0.write("geheim".toByteArray())
    check(until { ears.lost.size == 1 } && ears.lost[0].let { it.id() == ask.ptyId && it.text() == "geheim" && !it.maybeArrived() && it.why().key == "remote.errOffline" && "geheim" !in "$it" }, "Ohne Leitung Getipptes wird gemeldet: ${ears.lost.firstOrNull()}")
    ears.lost[0].sendAgain(); ears.lost[0].sendAgain(); delay(300)
    check(ears.lost.size == 2 && !ears.lost[0].canSendAgain(), "Noch einmal senden wirkt einmal")
    check(mute.order.isEmpty() && !mute.over, "Ohne Leitung behauptet niemand etwas über das Terminal: ${mute.order}")
    val none = Screen(); val far1 = c.attach(ask.ptyId!! + "-weg", none, false)
    check(until { none.order == "A" } && !none.over, "Was es dort nicht gibt, ist nicht da, aber nicht zu Ende")
    far1.detach(); far1.close()
    far0.detach(); far0.close(); gone.stop(); gone.close()

    val many = Client.demo("de", "viele", cache, Ears()); val big = many.projects()[0].id
    println("  Median: alle Sitzungen %.2f ms, Tafel mit 200 %.2f ms, Projekte %.2f ms, Funde eines Projekts %.2f ms, Sprungfeld %.2f ms".format(
        ms { many.sessions() }, ms { many.board(null, 200u) }, ms { many.projects() }, ms { many.assets(big) }, ms { many.jump("stütze", 20u) }))
    many.stop(); many.close()

    suspend fun rounds(n: Int) = repeat(n) { val x = Screen(); val t = c.attach(ask.ptyId!!, x, false); until(2) { x.resets.get() > 0 }; t.detach(); t.close() }
    // Der Heap hat eine feste Größe und ist von Anfang an belegt (probe/kotlin.sh). Sonst schwankt der Prozess mit ihm um 40 MB, und das verdeckt ein Leck ebenso, wie es eines vortäuscht.
    // Gezählt wird darum: der ganze Prozess, wie macOS ihn abrechnet (auch Ausgelagertes), und dazu, was im Heap nach dem Aufräumen noch lebt
    fun used(): Double {
        repeat(3) { System.gc(); Thread.sleep(80) }
        val all = ProcessBuilder("/usr/bin/footprint", "-f", "bytes", "${ProcessHandle.current().pid()}").start().inputStream.bufferedReader().readText()
        val heap = Runtime.getRuntime().let { it.totalMemory() - it.freeMemory() }
        return (Regex("phys_footprint: (\\d+)").find(all)!!.groupValues[1].toLong() + heap) / 1e6
    }
    // Ein Leck wächst in jedem Durchgang gleich weiter. Die JVM dagegen nimmt und gibt ab und zu auf einmal 10 bis 20 MB: Das darf weder ein Leck verdecken noch eines vortäuschen, darum zählt die mittlere Zunahme
    val steps = List(8) { rounds(1000); used() }
    println("  Speicher nach je 1000 Anhängen: " + steps.joinToString { "%.1f MB".format(it) })
    val grown = steps.zipWithNext { x, y -> y - x }.sorted()[3]
    check(grown < 3, "Von Durchgang zu Durchgang bleibt der Speicher gleich, %+.1f MB".format(grown))
    c.stop(); c.close()

    println("Echte Gegenstelle")
    val CODE = "Probe-Code-4711"; val other = Other(); val safe = Safe()
    val link = other.ask("w.r = await w.road('$CODE'); w.a = await w.pc('Büro-PC', w.r, '$CODE'); w.a.set({ projects: [w.project('laden')], sessions: [w.session('s1', 'laden', { ptyId: 't1', live: { pid: 1, status: 'idle', where: 'hier', startedAt: 1, statusAt: 5 } })] }); w.a.term('t1', 'laden', 's1'); w.a.print('t1', 'Hallo 🙂 '); return (await w.a.hub.invite(w.ALL)).link")
    val options = Options("$cache/daten", "$cache/zwischen", "Pixel", "1.0.0")
    safe.locked = true
    check(key { Client(options, safe, safe, Ears()) } == "app.errVault", "Gesperrter Speicher")
    safe.locked = false
    var r = Client(options, safe, safe, Ears()); r.start()
    check(key { r.join(link.substringBefore('~')) } == "remote.relayCodeNeeded", "Ohne Zugangscode")
    r.join(link)
    val same = r.pairing()?.code ?: "-"
    var there = ""; for (i in 0 until 200) { there = other.ask("return w.a.hub.state().pairing?.code ?? ''"); if (there == same) break; delay(20) }
    check(there == same, "Ziffern auf beiden Seiten gleich")
    r.confirm(true); other.ask("w.a.hub.confirm(true); return 'ja'")
    check(until { r.peers().firstOrNull()?.status == PeerStatus.CONNECTED && r.sessions().size == 1 }, "Gekoppelt, Stand ist da")
    val seen = Screen(); val far = r.attach(r.sessions()[0].ptyId!!, seen, false)
    check(until { "Hallo 🙂" in seen.text }, "Terminal von drüben")
    far.write("ja🙂".toByteArray())
    var typed = ""; for (i in 0 until 200) { typed = other.ask("return w.a.ptys.get('t1').typed"); if (typed == "ja🙂") break; delay(20) }
    check(typed == "ja🙂", "Eingabe kommt drüben an")
    far.detach(); far.close()
    val id = r.device().id; r.stop(); r.close()
    r = Client(options, safe, safe, Ears())
    check(r.sessions().size == 1 && r.device().id == id, "Nach dem Neustart steht der letzte Stand ohne Netz da")
    r.start(); check(until { r.peers().firstOrNull()?.status == PeerStatus.CONNECTED }, "und verbindet sich wieder")
    r.stop(); r.close(); other.end()
    File(cache).deleteRecursively()
    println(if (failed == 0) "Alles in Ordnung" else "$failed Fehler")
    exitProcess(if (failed == 0) 0 else 1)
}
