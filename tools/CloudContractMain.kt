package com.folderspan.service.network

import com.folderspan.ui.state.main.TaskRuntimeUploadSessionReference
import com.russhwolf.settings.PreferencesSettings
import io.ktor.client.HttpClient
import io.ktor.client.engine.mock.*
import io.ktor.http.*
import io.ktor.utils.io.*
import java.io.ByteArrayOutputStream
import java.net.URI
import java.net.http.HttpClient as JavaHttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.time.Duration
import java.util.Base64
import kotlinx.coroutines.*
import kotlinx.serialization.json.*

/** Test-only transport injection; production provider URLs and validation remain unchanged. */
fun main() = runBlocking {
    val json = Json { encodeDefaults = true }
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    val forward = JavaHttpClient.newBuilder().connectTimeout(Duration.ofSeconds(5)).build()
    var http: HttpClient? = null
    var provider: StorageProvider? = null
    val sessions = mutableMapOf<String, StorageUploadSession>()
    val preferences = java.util.prefs.Preferences.userRoot().node("folderspan-cloud-contract")
    val store = StorageUploadSessionStore(PreferencesSettings(preferences))
    var serial = 0
    fun path(input: JsonObject) = json.decodeFromJsonElement<StoragePath>(input["path"] ?: buildJsonObject { put("path", "/") })
    fun state(value: StorageUploadSession, currentHandle: String? = null): JsonElement {
        val handle = currentHandle ?: (++serial).toString()
        sessions[handle] = value
        return buildJsonObject {
            put("handle", handle); put("target", json.encodeToJsonElement(value.target))
            put("size", value.size); put("confirmedOffset", value.confirmedOffset)
            put("status", value.status.name); put("entry", value.entry?.let { json.encodeToJsonElement(it) } ?: JsonNull)
        }
    }
    fun reference(input: JsonObject) = json.decodeFromJsonElement<TaskRuntimeUploadSessionReference>(input["reference"]!!)
    try {
        while (true) {
            val line = readlnOrNull() ?: break
            val input = json.parseToJsonElement(line).jsonObject
            val operation = input["op"]!!.jsonPrimitive.content
            if (operation == "quit") break
            val response = try {
                val value: JsonElement = when (operation) {
                    "init" -> {
                        http?.close()
                        val base = input["base"]!!.jsonPrimitive.content
                        http = HttpClient(MockEngine { request ->
                            val bytes = request.body.toByteArray()
                            val url = base + "/" + request.url.host + request.url.encodedPath +
                                request.url.encodedQuery.takeIf(String::isNotEmpty)?.let { "?$it" }.orEmpty()
                            val builder = HttpRequest.newBuilder(URI(url)).timeout(Duration.ofSeconds(15))
                                .method(request.method.value, HttpRequest.BodyPublishers.ofByteArray(bytes))
                            request.headers.entries().forEach { (name, values) ->
                                if (name.lowercase() !in setOf("host", "content-length", "connection", "expect", "upgrade"))
                                    values.forEach { builder.header(name, it) }
                            }
                            val result = forward.send(builder.build(), HttpResponse.BodyHandlers.ofInputStream())
                            val channel = ByteChannel(autoFlush = true)
                            scope.launch {
                                result.body().use { stream ->
                                    try {
                                        val buffer = ByteArray(64 * 1024)
                                        while (true) {
                                            val count = stream.read(buffer)
                                            if (count < 0) break
                                            if (count > 0) channel.writeFully(buffer, 0, count)
                                        }
                                        channel.close()
                                    } catch (failure: Throwable) { channel.close(failure) }
                                }
                            }
                            respond(channel, HttpStatusCode.fromValue(result.statusCode()), Headers.build {
                                result.headers().map().forEach { (name, values) -> values.forEach { append(name, it) } }
                            })
                        }) { followRedirects = false }
                        val config = json.decodeFromJsonElement<NetworkConnectionConfig>(input["config"]!!)
                        val api = StorageHttpApi({ "private-cloud-token" }, http,
                            capabilities = { if (config.extras.cloud.readOnly) StorageCapabilities.ReadOnly else StorageCapabilities.ReadWrite })
                        provider = when (config.protocol) {
                            "GoogleDrive" -> GoogleDriveNetworkClient(config, api)
                            "Dropbox" -> DropboxNetworkClient(config, api)
                            else -> error("Unsupported contract provider")
                        }
                        JsonPrimitive(true)
                    }
                    "manifest" -> JsonPrimitive(provider!!.readContentManifest("00000000-0000-4000-8000-000000000001").getOrThrow() != null)
                    "list" -> json.encodeToJsonElement(provider!!.list(path(input)).getOrThrow())
                    "stat" -> json.encodeToJsonElement(provider!!.stat(path(input)).getOrThrow())
                    "capabilities" -> json.encodeToJsonElement(provider!!.advancedCapabilities(path(input)).getOrThrow())
                    "download" -> {
                        val bytes = ByteArrayOutputStream()
                        (provider as ChunkReadableNetworkClient).downloadByChunks(path(input), input["size"]!!.jsonPrimitive.long) { part, _ ->
                            bytes.write(part); Result.success(Unit)
                        }.getOrThrow()
                        JsonPrimitive(Base64.getEncoder().encodeToString(bytes.toByteArray()))
                    }
                    "upload" -> {
                        val bytes = Base64.getDecoder().decode(input["bytes"]!!.jsonPrimitive.content)
                        var offset = 0
                        JsonPrimitive(provider!!.uploadFromSource(path(input), bytes.size.toLong(), readChunk = {
                            if (offset == bytes.size) null else {
                                val end = minOf(bytes.size, offset + 64 * 1024)
                                bytes.copyOfRange(offset, end).also { offset = end }
                            }
                        }).getOrThrow())
                    }
                    "mkdir" -> JsonPrimitive(provider!!.createFolder(path(input)).getOrThrow())
                    "create" -> JsonPrimitive(provider!!.createFile(path(input)).getOrThrow())
                    "rename" -> JsonPrimitive(provider!!.rename(path(input), input["destination"]!!.jsonPrimitive.content).getOrThrow())
                    "move" -> JsonPrimitive(provider!!.move(path(input), json.decodeFromJsonElement<StoragePath>(input["destination"]!!)).getOrThrow())
                    "delete" -> JsonPrimitive(provider!!.delete(path(input), input["directory"]!!.jsonPrimitive.boolean).getOrThrow())
                    "upload-start" -> state(provider!!.startUpload(path(input), input["size"]!!.jsonPrimitive.long).getOrThrow())
                    "upload-query", "upload-chunk", "upload-finish", "upload-cancel" -> {
                        val handle = input["handle"]!!.jsonPrimitive.content
                        val current = checkNotNull(sessions[handle])
                        val next = try {
                            when (operation) {
                                "upload-query" -> provider!!.queryUpload(current).getOrThrow()
                                "upload-chunk" -> provider!!.uploadChunk(current, input["offset"]!!.jsonPrimitive.long,
                                    Base64.getDecoder().decode(input["bytes"]!!.jsonPrimitive.content)).getOrThrow()
                                "upload-finish" -> provider!!.finishUpload(current).getOrThrow()
                                else -> { provider!!.cancelUpload(current).getOrThrow(); current.copy(status = StorageUploadStatus.CANCELLED) }
                            }
                        } catch (uncertain: StorageUploadUncertainException) { uncertain.session }
                        sessions[handle] = next
                        state(next, handle)
                    }
                    "versions" -> json.encodeToJsonElement(provider!!.listVersions(path(input), input["cursor"]?.jsonPrimitive?.contentOrNull).getOrThrow())
                    "version-read" -> {
                        val version = json.decodeFromJsonElement<StorageVersion>(input["version"]!!)
                        val bytes = ByteArrayOutputStream()
                        provider!!.readVersion(version) { part, _ -> bytes.write(part); Result.success(Unit) }.getOrThrow()
                        JsonPrimitive(Base64.getEncoder().encodeToString(bytes.toByteArray()))
                    }
                    "version-restore" -> json.encodeToJsonElement(provider!!.restoreVersion(
                        json.decodeFromJsonElement<StorageVersion>(input["version"]!!),
                        input["confirmed"]?.jsonPrimitive?.booleanOrNull == true).getOrThrow())
                    "shares" -> json.encodeToJsonElement(provider!!.listShares(path(input), input["cursor"]?.jsonPrimitive?.contentOrNull).getOrThrow())
                    "share-create" -> json.encodeToJsonElement(provider!!.createShare(path(input),
                        json.decodeFromJsonElement<StorageShareRequest>(input["request"]!!),
                        input["confirmed"]?.jsonPrimitive?.booleanOrNull == true).getOrThrow())
                    "share-revoke" -> {
                        provider!!.revokeShare(json.decodeFromJsonElement<StorageShare>(input["share"]!!)).getOrThrow()
                        buildJsonObject {}
                    }
                    "owner" -> JsonPrimitive(store.ownerRuntimeId)
                    "persistence-save" -> {
                        store.save(input["taskKey"]!!.jsonPrimitive.long, reference(input), sessions[input["handle"]!!.jsonPrimitive.content]!!)
                        JsonPrimitive(true)
                    }
                    "persistence-load" -> store.load(input["taskKey"]!!.jsonPrimitive.long, reference(input))
                        ?.let { state(provider!!.queryUpload(it).getOrThrow()) } ?: JsonNull
                    "persistence-delete" -> {
                        store.remove(input["taskKey"]!!.jsonPrimitive.long, reference(input)); JsonPrimitive(true)
                    }
                    else -> error("Unknown contract operation")
                }
                buildJsonObject { put("status", 200); put("value", value) }
            } catch (failure: Throwable) {
                buildJsonObject {
                    put("status", when (failure) { is IllegalArgumentException -> 400; is IllegalStateException -> 409; else -> 500 })
                    put("error", failure::class.simpleName.orEmpty())
                }
            }
            preferences.flush()
            println("@CLOUD@" + response)
        }
    } finally {
        http?.close()
        scope.cancel()
    }
}
