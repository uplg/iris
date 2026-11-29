package studio.kahn.iris.tv.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActionScope
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.tv.material3.Icon
import androidx.tv.material3.Text
import studio.kahn.iris.tv.ui.theme.IrisColor
import studio.kahn.iris.tv.ui.theme.IrisShape
import studio.kahn.iris.tv.ui.theme.IrisSize
import studio.kahn.iris.tv.ui.theme.IrisSpace
import studio.kahn.iris.tv.ui.theme.IrisType

/**
 * A one-line text field (the search field, the server URL). Foundation
 * [BasicTextField], so it takes the D-pad on a TV and the soft keyboard on
 * a phone alike. [label] names it for accessibility and shows as the
 * placeholder while empty. Focused: the accent ring. [masked]: a password, its characters
 * hidden and the keyboard a password one.
 *
 * The field owns its text while the person types and [value] follows through [onValueChange]:
 * a [value] that is not one of the texts typed since (the caller cleared or rewrote it)
 * replaces the field's.
 */
@Composable
fun TextInput(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    leadingIcon: ImageVector? = null,
    textStyle: TextStyle = IrisType.input,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    enabled: Boolean = true,
    masked: Boolean = false,
) {
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val state = remember { TextFieldState(value) }
    val typed = remember { TypedTexts(value) }
    val onChange by rememberUpdatedState(onValueChange)
    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }.collect { text ->
            if (typed.type(text)) onChange(text)
        }
    }
    LaunchedEffect(value) {
        if (!typed.handedBack(value) && state.text.toString() != value) state.setTextAndPlaceCursorAtEnd(value)
    }

    val actions by rememberUpdatedState(keyboardActions)
    val options = if (masked) keyboardOptions.copy(keyboardType = KeyboardType.Password) else keyboardOptions
    val onKeyboardAction = remember(options.imeAction) {
        KeyboardActionHandler { performDefault ->
            val action = actions.forAction(options.imeAction)
            if (action == null) {
                performDefault()
            } else {
                action(object : KeyboardActionScope {
                    override fun defaultKeyboardAction(imeAction: ImeAction) = performDefault()
                })
            }
        }
    }
    val style = textStyle.copy(color = IrisColor.ink)
    val decorator = TextFieldDecorator { inner ->
        Row(
            Modifier
                .focusRing(focused, IrisShape.card)
                .heightIn(min = IrisSize.controlLarge)
                .background(IrisColor.surface, IrisShape.card)
                .border(1.dp, IrisColor.line, IrisShape.card)
                .padding(horizontal = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(IrisSpace.s3),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (leadingIcon != null) {
                Icon(leadingIcon, contentDescription = null, tint = IrisColor.inkMuted, modifier = Modifier.size(IrisSize.icon))
            }
            Box(Modifier.weight(1f)) {
                if (state.text.isEmpty()) {
                    Text(label, style = textStyle.copy(fontSize = IrisType.inputHint.fontSize), color = IrisColor.inkMuted, maxLines = 1)
                }
                inner()
            }
        }
    }
    val named = modifier.semantics { contentDescription = label }
    if (masked) {
        BasicSecureTextField(
            state = state,
            modifier = named,
            enabled = enabled,
            textStyle = style,
            keyboardOptions = options,
            onKeyboardAction = onKeyboardAction,
            interactionSource = source,
            cursorBrush = SolidColor(IrisColor.accent),
            decorator = decorator,
            textObfuscationMode = TextObfuscationMode.Hidden,
        )
    } else {
        BasicTextField(
            state = state,
            modifier = named,
            enabled = enabled,
            textStyle = style,
            keyboardOptions = options,
            onKeyboardAction = onKeyboardAction,
            lineLimits = TextFieldLineLimits.SingleLine,
            interactionSource = source,
            cursorBrush = SolidColor(IrisColor.accent),
            decorator = decorator,
        )
    }
}

private fun KeyboardActions.forAction(action: ImeAction): (KeyboardActionScope.() -> Unit)? = when (action) {
    ImeAction.Done -> onDone
    ImeAction.Go -> onGo
    ImeAction.Next -> onNext
    ImeAction.Previous -> onPrevious
    ImeAction.Search -> onSearch
    ImeAction.Send -> onSend
    else -> null
}

/**
 * The texts typed in a field that its caller has not handed back as its value yet. The caller's
 * value trails the field by a frame or more: one of these coming back is an echo, anything
 * else is the caller's own text.
 */
internal class TypedTexts(initial: String) {
    private var last = initial
    private val waiting = ArrayDeque<String>()

    /** True when [text] is new and goes to the caller. */
    fun type(text: String): Boolean {
        if (text == last) return false
        last = text
        waiting.addLast(text)
        return true
    }

    /** True when [value] is an echo of what was typed; false when the caller set it. */
    fun handedBack(value: String): Boolean {
        val at = waiting.indexOf(value)
        if (at < 0) {
            waiting.clear()
            val same = value == last
            last = value
            return same
        }
        repeat(at + 1) { waiting.removeFirst() }
        return true
    }
}
