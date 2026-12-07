package dev.hearth;

import com.google.gson.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.Locale;
import java.util.concurrent.TimeoutException;
import net.lenni0451.commons.httpclient.exceptions.HttpRequestException;
import net.raphimc.minecraftauth.MinecraftAuth;
import net.raphimc.minecraftauth.java.JavaAuthManager;
import net.raphimc.minecraftauth.msa.data.MsaEnvironment;
import net.raphimc.minecraftauth.msa.model.MsaApplicationConfig;
import net.raphimc.minecraftauth.msa.service.impl.DeviceCodeMsaAuthService;
import net.raphimc.minecraftauth.util.http.exception.ApiHttpRequestException;

/**
 * Stateless JSON-lines adapter around MinecraftAuth: one request object per
 * stdin line, one event object per stdout line. No credential value is ever
 * written to stdout, stderr or an error event.
 *
 * Commands: login (device code), import (sign in with a Microsoft refresh
 * token that was issued to the same client ID), refresh and profile (continue
 * a serialized session).
 */
public final class AuthHelper {
    static String stage = "protocol";

    static void emit(JsonObject event) { System.out.println(event); System.out.flush(); }
    static JsonObject event(String type) { JsonObject o = new JsonObject(); o.addProperty("event", type); return o; }
    static void progress(String next) { stage = next; JsonObject e = event("progress"); e.addProperty("stage", stage); emit(e); }
    static String text(JsonObject r, String key) {
        return r.has(key) && r.get(key).isJsonPrimitive() ? r.get(key).getAsString().trim() : "";
    }

    static JavaAuthManager authenticate(JsonObject r) throws Exception {
        String clientId = text(r, "client_id");
        String command = text(r, "command");
        if (clientId.isEmpty() || command.isEmpty()) throw new IllegalArgumentException();
        var http = MinecraftAuth.createHttpClient("Hearth/0.1");
        var config = new MsaApplicationConfig(clientId, "XboxLive.signin offline_access", null, null, MsaEnvironment.MICROSOFT_ONLINE_COMMON);
        // A malformed request produces exactly one error event: nothing is emitted before it is validated.
        switch (command) {
            case "login":
                progress(command);
                return JavaAuthManager.create(http).msaApplicationConfig(config).login(DeviceCodeMsaAuthService::new, (java.util.function.Consumer<net.raphimc.minecraftauth.msa.model.MsaDeviceCode>) code -> {
                    JsonObject e = event("device_code");
                    e.addProperty("verification_url", code.getVerificationUri());
                    e.addProperty("user_code", code.getUserCode());
                    emit(e);
                });
            case "import": {
                String refreshToken = text(r, "refresh_token");
                if (refreshToken.isEmpty()) throw new IllegalArgumentException();
                progress(command);
                // MinecraftAuth refreshes with this client ID; the token must have been issued to it.
                return JavaAuthManager.create(http).msaApplicationConfig(config).login(refreshToken);
            }
            case "refresh":
            case "profile": {
                if (!r.has("session") || !r.get("session").isJsonObject()) throw new IllegalArgumentException();
                progress(command);
                JsonObject session = r.getAsJsonObject("session").deepCopy();
                // Never trust a serialized session's application config over the explicit request.
                session.add("msaApplicationConfig", MsaApplicationConfig.toJson(config));
                JavaAuthManager auth = JavaAuthManager.fromJson(http, session);
                if (command.equals("refresh")) { auth.getMsaToken().refresh(); auth.getMinecraftToken().refresh(); }
                return auth;
            }
            default:
                throw new IllegalArgumentException();
        }
    }

    static void request(JsonObject r) throws Exception {
        String command = text(r, "command");
        JavaAuthManager auth = authenticate(r);
        progress("minecraft_ownership");
        var token = auth.getMinecraftToken().getUpToDate();
        var items = auth.getMinecraftEntitlements().getUpToDate().getItems();
        boolean owned = items.contains("game_minecraft") || items.contains("product_minecraft");
        if (!owned) throw new SecurityException();
        var profile = auth.getMinecraftProfile().getUpToDate();
        JsonObject e = event(command.equals("profile") ? "profile" : "session");
        e.addProperty("name", profile.getName());
        e.addProperty("uuid", profile.getId().toString().replace("-", ""));
        e.addProperty("owned", owned);
        if (!command.equals("profile")) {
            e.add("session", JavaAuthManager.toJson(auth));
            e.addProperty("access_token", token.getToken());
            e.addProperty("expires_at", token.getExpireTimeMs() / 1000);
        }
        emit(e);
    }

    /** OAuth error codes are safe to forward; everything else is reduced to letters and underscores. */
    static String sanitize(String code) {
        if (code == null) return "unknown";
        StringBuilder out = new StringBuilder();
        for (char c : code.toLowerCase(Locale.ROOT).toCharArray()) {
            if (out.length() >= 40) break;
            if ((c >= 'a' && c <= 'z') || c == '_') out.append(c);
            else if (out.length() > 0 && out.charAt(out.length() - 1) != '_') out.append('_');
        }
        return out.length() == 0 ? "unknown" : out.toString();
    }

    /** Classifies a failure into a stable code so the launcher can explain it without guessing. */
    static JsonObject failure(Exception error) {
        String code = "unexpected";
        Integer status = null;
        boolean sawIo = false;
        for (Throwable cause = error; cause != null; cause = cause.getCause()) {
            if (cause instanceof ApiHttpRequestException api) {
                status = api.getResponse().getStatusCode();
                code = "msa_" + sanitize(api.getError());
                break;
            }
            if (cause instanceof HttpRequestException http) {
                status = http.getResponse().getStatusCode();
                code = "http";
                break;
            }
            if (cause instanceof TimeoutException) { code = "timeout"; break; }
            if (cause instanceof SecurityException) { code = "not_owned"; break; }
            if (cause instanceof IllegalArgumentException || cause instanceof JsonParseException) { code = "invalid_request"; break; }
            if (cause instanceof InterruptedException) { code = "interrupted"; break; }
            if (cause instanceof IOException) sawIo = true;
        }
        boolean network = status == null && sawIo;
        if (network) code = "network";
        JsonObject e = event("error");
        e.addProperty("stage", stage);
        e.addProperty("code", code);
        if (status != null) e.addProperty("status", status);
        e.addProperty("network", network);
        e.addProperty("message", "Sign-in failed. Check account ownership, network, and MSA client configuration.");
        return e;
    }

    public static void main(String[] args) throws IOException {
        BufferedReader reader = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        String line;
        while ((line = reader.readLine()) != null) {
            try {
                stage = "protocol";
                if (line.length() > 1048576) throw new IllegalArgumentException();
                JsonElement parsed = JsonParser.parseString(line);
                if (!parsed.isJsonObject()) throw new IllegalArgumentException();
                request(parsed.getAsJsonObject());
            } catch (Exception error) {
                emit(failure(error));
            }
        }
    }
}
