package com.folderspan.service.network

import java.io.FileInputStream
import java.io.FileOutputStream
import java.nio.file.Paths
import java.util.Base64
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.*

/** External test bridge compiled against the unmodified pinned core jar. */
fun main() {
    val json = Json { encodeDefaults = true }
    val encoder = Base64.getEncoder()
    val decoder = Base64.getDecoder()
    while (true) {
        val input = readlnOrNull()?.let { json.parseToJsonElement(it).jsonObject } ?: break
        fun text(name: String) = input[name]!!.jsonPrimitive.content
        val operation = text("op")
        if (operation == "quit") break
        fun key() = decoder.decode(text("key"))
        fun bytes() = decoder.decode(text("bytes"))
        val result = try {
            val value: JsonElement = when (operation) {
                "encode-commit" -> JsonPrimitive(encoder.encodeToString(StorageContentCommitCodec.encode(
                    json.decodeFromJsonElement<StorageContentCommit>(input["record"]!!), key())))
                "decode-commit" -> json.encodeToJsonElement(StorageContentCommitCodec.decode(bytes(), key(), text("id")))
                "object-scope" -> JsonPrimitive(storageContentObjectScope(text("id"), text("objectId")))
                "history", "history-heads" -> {
                    val history = StorageContentHistory.replay(text("id"),
                        json.decodeFromJsonElement<List<StorageContentCommit>>(input["records"]!!))
                    if (operation == "history-heads") buildJsonObject {
                        history.heads.toSortedMap().forEach { (id, heads) ->
                            put(id, JsonArray(heads.map { it.operationId }.sorted().map(::JsonPrimitive)))
                        }
                    } else JsonArray(history.liveEntries().sortedBy { it.entryId }.map {
                        buildJsonObject { put("entryId", it.entryId); put("operationId", it.operationId); put("path", history.path(it)) }
                    })
                }
                "encrypt" -> {
                    FileInputStream(text("source")).use { source ->
                        FileOutputStream(text("destination")).use { destination ->
                            StorageContentEncryptionV1.encrypt(source, destination, key(), text("scope"))
                        }
                    }
                    JsonPrimitive(true)
                }
                "decrypt" -> {
                    var calls = 0L
                    FileInputStream(text("source")).use { source ->
                        StorageContentEncryptionV1.decryptAndPublish(source, Paths.get(text("destination")), key(), text("scope")) {
                            calls++
                            if (input["cancelAfter"]?.jsonPrimitive?.long?.let { calls >= it } == true) throw CancellationException("cancelled")
                        }
                    }
                    JsonPrimitive(true)
                }
                "export-v1" -> JsonPrimitive(encoder.encodeToString(StorageContentEncryptionV1.exportRecovery(key(), text("scope"), text("password").toCharArray())))
                "import-v1" -> JsonPrimitive(encoder.encodeToString(StorageContentEncryptionV1.importRecovery(bytes(), text("scope"), text("password").toCharArray())))
                "export-v2" -> JsonPrimitive(encoder.encodeToString(StorageContentRecoveryV2.exportRecovery(key(), text("scope"), text("id"), text("password").toCharArray())))
                "import-v2" -> StorageContentRecoveryV2.importRecovery(bytes(), text("scope"), text("password").toCharArray()).let {
                    buildJsonObject { put("key", encoder.encodeToString(it.key)); put("id", it.anchor) }
                }
                "create-password" -> JsonPrimitive(encoder.encodeToString(StorageContentPasswordLocation.create(text("id"), key(), text("password").toCharArray())))
                "unlock-password" -> StorageContentPasswordLocation.unlock(bytes(), text("password").toCharArray()).let {
                    buildJsonObject { put("key", encoder.encodeToString(it.key)); put("id", it.vaultId) }
                }
                "password-id" -> JsonPrimitive(StorageContentPasswordLocation.vaultId(bytes()))
                else -> error("unknown operation")
            }
            buildJsonObject { put("status", 200); put("value", value) }
        } catch (error: Exception) {
            buildJsonObject { put("status", 400); put("value", (error as? StorageContentException)?.code?.name?.let(::JsonPrimitive) ?: JsonNull) }
        }
        println("@CLOUD@" + json.encodeToString(JsonElement.serializer(), result))
        System.out.flush()
    }
}
