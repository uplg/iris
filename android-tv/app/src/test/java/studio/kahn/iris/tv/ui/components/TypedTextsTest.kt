package studio.kahn.iris.tv.ui.components

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TypedTextsTest {
    @Test
    fun whatWasTypedComingBackIsAnEcho() {
        val typed = TypedTexts("")
        assertTrue(typed.type("a"))
        assertTrue(typed.type("ab"))
        assertTrue(typed.handedBack("a"))
        assertTrue(typed.handedBack("ab"))
    }

    @Test
    fun aCallerThatSkipsAheadStillEchoes() {
        val typed = TypedTexts("")
        typed.type("a")
        typed.type("ab")
        assertTrue(typed.handedBack("ab"))
        assertFalse("nothing is waiting any more", typed.handedBack("a"))
    }

    @Test
    fun typingThenErasingBeforeTheCallerAnswersLosesNothing() {
        val typed = TypedTexts("")
        assertTrue(typed.type("a"))
        assertTrue("back to the first text is still a change", typed.type(""))
        assertTrue(typed.handedBack("a"))
        assertTrue(typed.handedBack(""))
    }

    @Test
    fun theCallersOwnTextIsNotAnEcho() {
        val typed = TypedTexts("")
        typed.type("a")
        assertFalse(typed.handedBack("A"))
        assertFalse("the field then takes it without sending it back", typed.type("A"))
    }

    @Test
    fun theFirstValueIsNeitherTypedNorNew() {
        val typed = TypedTexts("iris.local")
        assertFalse(typed.type("iris.local"))
        assertTrue(typed.handedBack("iris.local"))
    }
}
