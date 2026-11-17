package com.folderspan.service.network

import com.folderspan.service.webui.WebUiPlatformSession
import com.folderspan.service.webui.storageContentPlatformRequest
import com.folderspan.service.http.server.linkshare.*
import java.nio.file.Files
import java.nio.file.Paths
import java.net.URLEncoder
import java.util.Base64
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.*
import okio.Path.Companion.toPath

/** Calls the real pinned content route/session; only synthetic provider IO is controlled by the runner. */
fun main(args: Array<String>) = runBlocking {
    val json = Json { encodeDefaults = true }
    val root = Paths.get(args.single()).toAbsolutePath()
    Files.createDirectories(root)
    val session = WebUiPlatformSession("content-contract")
    val settings = createStorageContentSettings()
    fun context() = StorageContentHostContext(keys = StorageContentKeyStore(settings), settings = settings,
        cacheRoot = root.resolve("stages").toString().toPath())
    suspend fun exchange(operation: String, body: JsonObject = buildJsonObject {},
        method: String = "POST", query: String = "", bytes: ByteArray? = null): Pair<Int, JsonElement> {
        val request = LinkShareHttpRequest.from(method, "/api/web-ui/platform/storage/content/"+operation+query,
            remoteHost = "127.0.0.1", scheme = "https", host = "localhost",
            body = LinkShareHttpRequestBody.Bytes(bytes ?: json.encodeToString(JsonObject.serializer(), body).encodeToByteArray()))
        val response = storageContentPlatformRequest(request, session, createContext = ::context)
        val data = (response.body as LinkShareHttpResponseBody.Bytes).bytes
        val value = if (response.statusCode != 200) {
            json.parseToJsonElement(data.decodeToString()).jsonObject["code"]?.jsonPrimitive?.content
                ?.removePrefix("storage-content:")?.takeIf { it != "invalid_argument" && it != "resource_unavailable" }
                ?.let(::JsonPrimitive) ?: JsonNull
        } else if (response.header("Content-Type")?.startsWith("application/octet-stream") == true) {
            JsonPrimitive(Base64.getEncoder().encodeToString(data))
        } else json.parseToJsonElement(data.decodeToString())
        return response.statusCode to value
    }
    var handle = exchange("open").second.jsonObject["id"]!!.jsonPrimitive.content
    var config: JsonElement? = null
    fun encoded(value: String) = URLEncoder.encode(value, Charsets.UTF_8)
    try {
        while (true) {
            val input = readlnOrNull()?.let { json.parseToJsonElement(it).jsonObject } ?: break
            fun text(name: String) = input[name]!!.jsonPrimitive.content
            fun provider() = NetworkClientFactory.create(json.decodeFromJsonElement<NetworkConnectionConfig>(config!!))
            val operation = text("op")
            if (operation == "quit") break
            val result = try {
                val response: Pair<Int, JsonElement> = when (operation) {
                    "init" -> { config = input["config"]!!; 200 to JsonPrimitive(true) }
                    "reset-context" -> {
                        session.release(handle)
                        handle = exchange("open").second.jsonObject["id"]!!.jsonPrimitive.content
                        200 to JsonPrimitive(true)
                    }
                    "provider-list" -> {
                        val provider=provider()
                        try { 200 to json.encodeToJsonElement(provider.list(json.decodeFromJsonElement<StoragePath>(input["path"]!!)).getOrThrow()) }
                        finally { provider.close() }
                    }
                    "provider-mutate" -> {
                        val provider=provider()
                        try {
                            val path=json.decodeFromJsonElement<StoragePath>(input["path"]!!)
                            val target=json.decodeFromJsonElement<StoragePath>(input["destination"]!!)
                            val directory=input["directory"]!!.jsonPrimitive.boolean
                            val result=when(text("operation")){
                                "/mkdir"->provider.createFolder(path)
                                "/create"->provider.createFile(path)
                                "/rename"->provider.rename(path,target.path)
                                "/copy"->provider.copyFile(path,target)
                                "/delete"->provider.delete(path,directory)
                                "/delete-empty-directory"->provider.deleteEmptyDirectory(path)
                                else->error("Unknown fixture operation")
                            }.getOrThrow()
                            200 to JsonPrimitive(result)
                        } finally { provider.close() }
                    }
                    "upload-file" -> {
                        val provider = provider()
                        try { 200 to JsonPrimitive(provider.upload(text("source"),
                            json.decodeFromJsonElement<StoragePath>(input["path"]!!), input["size"]!!.jsonPrimitive.long).getOrThrow()) }
                        finally { provider.close() }
                    }
                    "download-file" -> {
                        val provider = provider()
                        try { 200 to JsonPrimitive(provider.download(json.decodeFromJsonElement<StoragePath>(input["path"]!!),
                            text("destination"), input["size"]!!.jsonPrimitive.long).getOrThrow()) }
                        finally { provider.close() }
                    }
                    "stat" -> {
                        val provider = provider()
                        try { 200 to json.encodeToJsonElement(provider.stat(json.decodeFromJsonElement<StoragePath>(input["path"]!!)).getOrThrow()) }
                        finally { provider.close() }
                    }
                    "private-write", "private-read", "private-metadata", "private-delete" -> {
                        val query = mutableMapOf("handle" to handle, "path" to text("path"),
                            "taskKey" to (input["taskKey"]?.jsonPrimitive?.content ?: "17"),
                            "taskReference" to (input["taskReference"]?.jsonPrimitive?.content ?: "00000000-0000-4000-8000-000000000017"))
                        for (key in listOf("offset", "length", "size")) input[key]?.let { query[key] = it.jsonPrimitive.content }
                        if (operation == "private-metadata") query["metadata"] = "true"
                        val method = when (operation) { "private-write" -> "PUT"; "private-delete" -> "DELETE"; else -> "GET" }
                        exchange("private-file", method = method, query = query.entries.joinToString("&", prefix = "?") {
                            encoded(it.key)+"="+encoded(it.value) },
                            bytes = input["bytes"]?.jsonPrimitive?.content?.let { Base64.getDecoder().decode(it) } ?: byteArrayOf())
                    }
                    else -> {
                        val body = input.toMutableMap()
                        body.remove("op"); body["handle"] = JsonPrimitive(handle); body["config"] = config ?: JsonNull
                        body.putIfAbsent("taskKey", JsonPrimitive(17))
                        body.putIfAbsent("taskReference", JsonPrimitive("00000000-0000-4000-8000-000000000017"))
                        for ((from, to) in listOf("path" to (if (operation in setOf("stage-identity", "stage-complete", "prepare", "publish")) "stagedPath" else "target"),
                            "directory" to "isDirectory", "identity" to "expectedIdentity",
                            "destination" to (if (operation == "publish") "destinationPath" else "destination"))) {
                            body.remove(from)?.let { body[to] = it }
                        }
                        exchange(when (operation) { "setup" -> "setup-password"; "unlock" -> "unlock-password"; else -> operation }, JsonObject(body))
                    }
                }
                java.util.prefs.Preferences.userRoot().flush()
                buildJsonObject { put("status", response.first); put("value", response.second) }
            } catch (error: Exception) {
                System.err.println(operation + ": " + error.javaClass.simpleName + ": " + error.message)
                val status = when (error) {
                    is com.folderspan.exception.AuthorityException -> 403
                    is StorageContentException, is IllegalArgumentException -> 400
                    is IllegalStateException -> 409
                    else -> 500
                }
                buildJsonObject {
                    put("status", status)
                    put("value", (error as? StorageContentException)?.code?.name?.let(::JsonPrimitive) ?: JsonNull)
                }
            }
            println("@CLOUD@" + json.encodeToString(JsonElement.serializer(), result))
            System.out.flush()
        }
    } finally {
        session.close()
        java.util.prefs.Preferences.userRoot().flush()
    }
}
