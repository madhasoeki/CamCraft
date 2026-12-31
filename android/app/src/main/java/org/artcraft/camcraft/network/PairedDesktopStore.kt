package org.artcraft.camcraft.network

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.encodeToString
import org.artcraft.camcraft.protocol.CcftJson

/** A PC the user approved. [publicKey] is its lowercase hex SEC1 point and its only identity. */
@Serializable
data class PairedDesktop(
    val publicKey: String,
    val name: String,
)

/**
 * Persistent list of approved PCs. Unreadable data yields an empty list, so a damaged store asks the
 * user again instead of trusting anyone.
 */
class PairedDesktopStore(
    load: () -> String?,
    private val save: (String) -> Unit,
) {
    private val lock = Any()
    private val _desktops = MutableStateFlow(parse(load()))
    val desktops: StateFlow<List<PairedDesktop>> = _desktops.asStateFlow()

    fun isPaired(publicKey: String): Boolean = _desktops.value.any { it.publicKey == publicKey }

    fun add(desktop: PairedDesktop) = replace { list ->
        list.filterNot { it.publicKey == desktop.publicKey } + desktop
    }

    fun remove(publicKey: String) = replace { list -> list.filterNot { it.publicKey == publicKey } }

    private fun replace(change: (List<PairedDesktop>) -> List<PairedDesktop>) {
        synchronized(lock) {
            val next = change(_desktops.value)
            save(CcftJson.encodeToString(next))
            _desktops.value = next
        }
    }

    private companion object {
        fun parse(json: String?): List<PairedDesktop> {
            if (json == null) return emptyList()
            return try {
                CcftJson.decodeFromString<List<PairedDesktop>>(json)
            } catch (_: SerializationException) {
                emptyList()
            } catch (_: IllegalArgumentException) {
                emptyList()
            }
        }
    }
}
