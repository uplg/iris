package studio.kahn.iris.tv.data

import android.content.Context
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

/**
 * How the search results are laid out (web `search/view.ts`): [TITLES] the
 * TMDB titles the words could mean (the default), [GRID] a poster per
 * release, [LIST] a row per release with its full name. Kept per device.
 */
enum class SearchViewMode { TITLES, GRID, LIST }

/**
 * How big the whole interface draws on this device (Settings → This TV): words, buttons and
 * spacing grow together by [scale]; the picture of a video does not. For a TV watched from
 * far away. Kept per device.
 */
enum class InterfaceSize(val label: String, val scale: Float) {
    Default("Default", 1f),
    Larger("Larger", 1.15f),
    Largest("Largest", 1.3f),
    ;

    companion object {
        /** Unknown or missing reads as [Default]: a value written by a newer build degrades instead of crashing. */
        fun named(name: String?): InterfaceSize = entries.firstOrNull { it.name == name } ?: Default
    }
}

/**
 * What the player does with a track of more than two channels (Settings → This TV). [Auto]
 * leaves it to Android, as ever, except on a box known to drop the centre channel
 * ([losesCentreChannel]), where the player mixes it to stereo itself. [Stereo] and [Surround]
 * say it outright, for a box the list does not know. Kept per device.
 */
enum class SoundOutput(val label: String) {
    Auto("Automatic"),
    Stereo("Stereo"),
    Surround("Surround"),
    ;

    /** Whether the player itself mixes down to stereo on a box whose chip reads [chip]. */
    fun mixesToStereo(chip: String): Boolean = when (this) {
        Auto -> losesCentreChannel(chip)
        Stereo -> true
        Surround -> false
    }

    companion object {
        fun named(name: String?): SoundOutput = entries.firstOrNull { it.name == name } ?: Auto
    }
}

private val Context.prefsDataStore by preferencesDataStore("iris_prefs")

private val KEY_SEARCH_VIEW_MODE = stringPreferencesKey("search_view_mode")
private val KEY_LIBRARY_VIEW = stringPreferencesKey("library_view")
private val KEY_INTERFACE_SIZE = stringPreferencesKey("interface_size")
private val KEY_RELEASE_SEEN = stringPreferencesKey("release_seen")
private val KEY_SOUND_OUTPUT = stringPreferencesKey("sound_output")
private val KEY_PLAYER_VOLUME = intPreferencesKey("player_volume")

/**
 * Small client-side UI preferences — NOT session / auth state (that's
 * [SessionStore]). Its own DataStore file so logging out / clearing the
 * session never resets display preferences.
 */
class PrefsStore(private val context: Context) {
    val searchViewMode: Flow<SearchViewMode> = context.prefsDataStore.data
        .map { prefs: Preferences ->
            // Unknown or missing reads as TITLES: a value written by a newer
            // build degrades instead of crashing.
            SearchViewMode.entries.firstOrNull { it.name == prefs[KEY_SEARCH_VIEW_MODE] } ?: SearchViewMode.TITLES
        }

    suspend fun setSearchViewMode(mode: SearchViewMode) {
        context.prefsDataStore.edit { it[KEY_SEARCH_VIEW_MODE] = mode.name }
    }

    /**
     * The library's view last chosen on this device (web `LIBRARY_VIEW_KEY`), by name; null
     * until one is chosen. The library reads an unknown name as its first view.
     */
    val libraryView: Flow<String?> = context.prefsDataStore.data.map { it[KEY_LIBRARY_VIEW] }

    suspend fun setLibraryView(name: String) {
        context.prefsDataStore.edit { it[KEY_LIBRARY_VIEW] = name }
    }

    /** The last version whose update sentence this TV has had (web `STORAGE.releaseSeen`). */
    val releaseSeen: Flow<String?> = context.prefsDataStore.data.map { it[KEY_RELEASE_SEEN] }

    suspend fun setReleaseSeen(version: String) {
        context.prefsDataStore.edit { it[KEY_RELEASE_SEEN] = version }
    }

    val interfaceSize: Flow<InterfaceSize> = context.prefsDataStore.data.map { InterfaceSize.named(it[KEY_INTERFACE_SIZE]) }

    suspend fun setInterfaceSize(size: InterfaceSize) {
        context.prefsDataStore.edit { it[KEY_INTERFACE_SIZE] = size.name }
    }

    val soundOutput: Flow<SoundOutput> = context.prefsDataStore.data.map { SoundOutput.named(it[KEY_SOUND_OUTPUT]) }

    suspend fun setSoundOutput(output: SoundOutput) {
        context.prefsDataStore.edit { it[KEY_SOUND_OUTPUT] = output.name }
    }

    /** The player's own volume on this device, 0 to 100; the remote's volume stays the TV's. */
    val playerVolume: Flow<Int> = context.prefsDataStore.data.map { (it[KEY_PLAYER_VOLUME] ?: PLAYER_VOLUME_FULL).coerceIn(0, PLAYER_VOLUME_FULL) }

    suspend fun setPlayerVolume(percent: Int) {
        context.prefsDataStore.edit { it[KEY_PLAYER_VOLUME] = percent }
    }
}

const val PLAYER_VOLUME_FULL = 100

/** What one press of ← or → moves the player's volume by. */
const val PLAYER_VOLUME_STEP = 5
