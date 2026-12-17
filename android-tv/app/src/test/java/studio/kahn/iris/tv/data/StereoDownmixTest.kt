package studio.kahn.iris.tv.data

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Robolectric: the processor keeps its matrices in an `android.util.SparseArray`. */
@RunWith(RobolectricTestRunner::class)
class StereoDownmixTest {
    /** One frame of [samples] (16-bit, one per channel) through the downmix: what comes out. */
    private fun downmix(vararg samples: Int): List<Int> {
        val mix = stereoDownmix()
        mix.configure(AudioFormat(48_000, samples.size, C.ENCODING_PCM_16BIT))
        mix.flush(AudioProcessor.StreamMetadata.DEFAULT)
        val input = ByteBuffer.allocateDirect(samples.size * 2).order(ByteOrder.nativeOrder())
        samples.forEach { input.putShort(it.toShort()) }
        input.flip()
        if (!mix.isActive) return samples.toList()
        mix.queueInput(input)
        val out = mix.output
        return List(out.remaining() / 2) { out.getShort().toInt() }
    }

    @Test
    fun theDialogueOfA51TrackReachesBothSpeakers() {
        // FL FR FC LFE BL BR: only the centre speaks.
        val (left, right) = downmix(0, 0, 10_000, 0, 0, 0)
        assertEquals(7_071.0, left.toDouble(), 2.0)
        assertEquals(left, right)
    }

    @Test
    fun eachSideStaysOnItsSide() {
        assertEquals(listOf(10_000, 0), downmix(10_000, 0, 0, 0, 0, 0))
        val (backLeft, backRight) = downmix(0, 0, 0, 0, 0, 10_000)
        assertEquals(0, backLeft)
        assertEquals(7_071.0, backRight.toDouble(), 2.0)
        // 7.1: FL FR FC LFE BL BR SL SR.
        val (left, right) = downmix(0, 0, 10_000, 0, 0, 0, 0, 0)
        assertEquals(left, right)
        val (sideLeft, sideRight) = downmix(0, 0, 0, 0, 0, 0, 10_000, 0)
        assertTrue(sideLeft > 0)
        assertEquals(0, sideRight)
    }

    @Test
    fun stereoAndMonoPassUntouched() {
        assertEquals(listOf(1_000, -2_000), downmix(1_000, -2_000))
        assertEquals(listOf(1_000), downmix(1_000))
    }
}
