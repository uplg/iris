package studio.kahn.iris.tv.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SoundOutputTest {
    private val rockchip = "rk30sdk · rk30board · rk3328_box · Rockchip RK3328"
    private val chromecast = "Amlogic S805X2 · boreal"

    @Test
    fun automaticMixesOnlyOnABoxKnownToLoseTheCentre() {
        assertTrue(SoundOutput.Auto.mixesToStereo(rockchip))
        assertTrue(SoundOutput.Auto.mixesToStereo("RK3318"))
        assertFalse("every other box plays as before", SoundOutput.Auto.mixesToStereo(chromecast))
        assertFalse(SoundOutput.Auto.mixesToStereo(""))
    }

    @Test
    fun aRockchipBoxThatNeverNamesItsChipIsKnownByItsModel() {
        assertTrue(SoundOutput.Auto.mixesToStereo("rk30sdk · rk30board · MX10.p.00.d4"))
        assertFalse("another Rockchip box", SoundOutput.Auto.mixesToStereo("rk30sdk · rk30board · H96 Max"))
        assertFalse("the Allwinner MX10 Pro", SoundOutput.Auto.mixesToStereo("exdroid · sun50iw6p1 · MX10 PRO"))
    }

    @Test
    fun aChoiceBeatsTheList() {
        assertTrue(SoundOutput.Stereo.mixesToStereo(chromecast))
        assertFalse(SoundOutput.Surround.mixesToStereo(rockchip))
    }

    @Test
    fun anUnknownNameReadsAsAutomatic() {
        assertEquals(SoundOutput.Auto, SoundOutput.named(null))
        assertEquals(SoundOutput.Auto, SoundOutput.named("Binaural"))
        assertEquals(SoundOutput.Stereo, SoundOutput.named("Stereo"))
    }
}
