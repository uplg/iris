package studio.kahn.iris.tv.ui.screens.player

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ChromeAutoHideTest {
    private fun hides(
        mode: ChromeMode,
        panel: PlayerPanel = PlayerPanel.None,
        playing: Boolean = true,
        held: Boolean = false,
    ) = hidesByItself(mode, panel, playing, held)

    @Test
    fun overAPlayingPictureItLeavesWhereverTheFocusIs() {
        assertTrue(hides(ChromeMode.Peek))
        assertTrue("the focus in the buttons no longer keeps it", hides(ChromeMode.Engaged))
    }

    @Test
    fun itStaysWhilePausedOrUnderSomething() {
        assertFalse(hides(ChromeMode.Engaged, playing = false))
        assertFalse(hides(ChromeMode.Peek, playing = false))
        assertFalse(hides(ChromeMode.Engaged, panel = PlayerPanel.Tracks))
        assertFalse(hides(ChromeMode.Peek, panel = PlayerPanel.Episodes))
        assertFalse("a dialog, an error, the end", hides(ChromeMode.Engaged, held = true))
        assertFalse(hides(ChromeMode.Hidden))
    }
}
