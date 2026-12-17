package studio.kahn.iris.tv.data

import android.content.Context
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.Json
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import retrofit2.Retrofit
import retrofit2.converter.kotlinx.serialization.asConverterFactory

/**
 * Singletons (HTTP, JSON, persistence). Recreated whenever the Iris server
 * URL changes, since the Retrofit base URL is baked at construction time.
 */
interface AppContainer {
    val sessionStore: SessionStore
    /** Client-side UI preferences (search layout, …). Separate from
     *  [sessionStore] so clearing the session keeps display choices. */
    val prefsStore: PrefsStore
    val okHttpClient: OkHttpClient
    /** Separate OkHttp client for Media3 streaming — see
     *  [deriveMediaOkHttpClient] for the Fire-TV rationale. Owns its own
     *  `ConnectionPool` + `Dispatcher` and has no `callTimeout`. NEVER
     *  reuse this for JSON RPC — it's tuned for long-lived byte-range
     *  streams. */
    val mediaOkHttpClient: OkHttpClient
    /** The client of the APK host ([buildUpdateOkHttpClient]): never the session's cookies. */
    val updateOkHttpClient: OkHttpClient
    /** The in-app update, one per process: its check and its download outlive any screen. */
    val updates: AppUpdates
    val channels: ChannelsService
    /**
     * Process-lifetime scope for fire-and-forget background work that
     * MUST outlive the composable that started it. Typical user:
     * `saveProgress` calls fired from a `DisposableEffect.onDispose`
     * when the user navigates back — `rememberCoroutineScope` would
     * cancel before the request leaves the device, dropping the user's
     * latest audio / subtitle picks. Use sparingly; the scope never
     * gets cancelled, so anything started here keeps a coroutine alive
     * until it completes naturally.
     */
    val applicationScope: CoroutineScope
    /**
     * Flips to `true` the first time the backend answers with `426
     * Upgrade Required`, signalling this APK is below the server's
     * `MIN_TV_VERSION`. The root composable observes it and shows a
     * full-screen "please update" overlay that blocks the rest of the
     * UI until the user installs a newer APK.
     */
    val clientOutdated: StateFlow<Boolean>
    /** [PrefsStore.soundOutput], read eagerly from launch: a player is built with its value. */
    val soundOutput: StateFlow<SoundOutput>
    /** The player's volume on this device, 0 to 100. */
    val playerVolume: StateFlow<Int>
    /** Heard at once; stored behind, so a held key never reads a value not yet written. */
    fun setPlayerVolume(percent: Int)
    fun apiFor(baseUrl: String): IrisApi
}

/** The API of the paired server; fails (a read error said in words) when the TV is signed out. */
suspend fun AppContainer.api(): IrisApi =
    apiFor(sessionStore.serverUrl.first() ?: error("This TV is signed out. Pair it again from Settings."))

class DefaultAppContainer(context: Context) : AppContainer {
    override val sessionStore: SessionStore = SessionStore(context.applicationContext)
    override val prefsStore: PrefsStore = PrefsStore(context.applicationContext)
    private val outdatedFlag = MutableStateFlow(false)
    override val clientOutdated: StateFlow<Boolean> = outdatedFlag.asStateFlow()
    override val okHttpClient: OkHttpClient =
        buildOkHttpClient(sessionStore, context.applicationContext.cacheDir) { outdatedFlag.value = true }
    override val mediaOkHttpClient: OkHttpClient = deriveMediaOkHttpClient(okHttpClient)
    override val updateOkHttpClient: OkHttpClient by lazy { buildUpdateOkHttpClient() }
    override val updates: AppUpdates by lazy { AppUpdates(context.applicationContext, { updateOkHttpClient }, applicationScope) }
    override val channels: ChannelsService = ChannelsService(context.applicationContext)
    override val applicationScope: CoroutineScope =
        CoroutineScope(SupervisorJob() + Dispatchers.IO)
    override val soundOutput: StateFlow<SoundOutput> =
        prefsStore.soundOutput.stateIn(applicationScope, SharingStarted.Eagerly, SoundOutput.Auto)
    private val volume = MutableStateFlow(PLAYER_VOLUME_FULL)
    override val playerVolume: StateFlow<Int> = volume.asStateFlow()

    init {
        applicationScope.launch { volume.value = prefsStore.playerVolume.first() }
    }

    override fun setPlayerVolume(percent: Int) {
        val next = percent.coerceIn(0, PLAYER_VOLUME_FULL)
        volume.value = next
        applicationScope.launch { prefsStore.setPlayerVolume(next) }
    }

    private val json = Json {
        // Backward-compat guarantees for shipping APKs in the wild:
        //  - `ignoreUnknownKeys`: backend can add fields freely (e.g.
        //    `description_format`) without breaking older clients.
        //  - `coerceInputValues`: enum variants added on the backend
        //    fall back to the Kotlin default instead of throwing
        //    (forward-compat for `DescriptionFormat` / future enums).
        //  - `explicitNulls = false`: optional fields omitted when null,
        //    keeping payloads compact and avoiding nullable churn.
        ignoreUnknownKeys = true
        coerceInputValues = true
        explicitNulls = false
        // Serializers for the generated DTOs' @Contextual Java types
        // (OffsetDateTime / UUID) — openapi-generator's infra isn't emitted in
        // models-only mode, so they'd otherwise fail at runtime.
        serializersModule = irisSerializersModule
    }

    // One Retrofit + interface proxy per server URL: building them is costly
    // (reflection over every endpoint) and the URL only changes at pairing.
    private val apis = ConcurrentHashMap<String, IrisApi>()

    @OptIn(ExperimentalSerializationApi::class)
    override fun apiFor(baseUrl: String): IrisApi =
        apis.getOrPut(normalize(baseUrl)) {
            Retrofit.Builder()
                .baseUrl(normalize(baseUrl))
                .client(okHttpClient)
                .addConverterFactory(json.asConverterFactory("application/json".toMediaType()))
                .build()
                .create(IrisApi::class.java)
        }

    private fun normalize(url: String): String = serverBase(url)
}

/** The server's URL as a base for paths: with its trailing slash. */
fun serverBase(url: String): String = if (url.endsWith("/")) url else "$url/"

