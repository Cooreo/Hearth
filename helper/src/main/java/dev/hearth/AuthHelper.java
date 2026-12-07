package dev.hearth;

import com.google.gson.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import net.raphimc.minecraftauth.MinecraftAuth;
import net.raphimc.minecraftauth.java.JavaAuthManager;
import net.raphimc.minecraftauth.msa.model.MsaApplicationConfig;
import net.raphimc.minecraftauth.msa.data.MsaEnvironment;
import net.raphimc.minecraftauth.msa.service.impl.DeviceCodeMsaAuthService;

/** Stateless JSON-lines adapter. No credential values are printed in errors. */
public final class AuthHelper {
    static String stage="protocol";
    static void emit(JsonObject event) { System.out.println(event); System.out.flush(); }
    static JsonObject event(String type) { JsonObject o = new JsonObject(); o.addProperty("event", type); return o; }
    static void progress(String next) { stage=next; JsonObject e=event("progress"); e.addProperty("stage",stage); emit(e); }
    static void request(JsonObject r) throws Exception {
        if (!r.has("client_id") || r.get("client_id").getAsString().trim().isEmpty()) throw new IllegalArgumentException();
        String clientId=r.get("client_id").getAsString();
        String command=r.get("command").getAsString();
        var http=MinecraftAuth.createHttpClient("Hearth/0.1");
        var config=new MsaApplicationConfig(clientId,"XboxLive.signin offline_access",null,null,MsaEnvironment.MICROSOFT_ONLINE_COMMON);
        JavaAuthManager auth;
        progress(command);
        if (command.equals("login")) {
            auth=JavaAuthManager.create(http).msaApplicationConfig(config).login(DeviceCodeMsaAuthService::new, (java.util.function.Consumer<net.raphimc.minecraftauth.msa.model.MsaDeviceCode>) code -> {
                JsonObject e=event("device_code"); e.addProperty("verification_url",code.getVerificationUri()); e.addProperty("user_code",code.getUserCode()); emit(e);
            });
        } else if (command.equals("refresh") || command.equals("profile")) {
            JsonObject session=r.getAsJsonObject("session").deepCopy();
            // Never trust a serialized session's application config over the explicit request.
            session.add("msaApplicationConfig",MsaApplicationConfig.toJson(config));
            auth=JavaAuthManager.fromJson(http,session);
            if(command.equals("refresh")) {auth.getMsaToken().refresh(); auth.getMinecraftToken().refresh();}
        } else { throw new IllegalArgumentException(); }
        progress("minecraft_ownership");
        var token=auth.getMinecraftToken().getUpToDate();
        var items=auth.getMinecraftEntitlements().getUpToDate().getItems();
        boolean owned=items.contains("game_minecraft") || items.contains("product_minecraft");
        if(!owned) throw new SecurityException();
        var profile=auth.getMinecraftProfile().getUpToDate();
        JsonObject e=event(command.equals("profile")?"profile":"session");
        e.addProperty("name",profile.getName()); e.addProperty("uuid",profile.getId().toString().replace("-","")); e.addProperty("owned",owned);
        if(!command.equals("profile")) {e.add("session",JavaAuthManager.toJson(auth)); e.addProperty("access_token",token.getToken()); e.addProperty("expires_at",token.getExpireTimeMs()/1000);}
        emit(e);
    }
    public static void main(String[] args) throws IOException {
        BufferedReader reader=new BufferedReader(new InputStreamReader(System.in,StandardCharsets.UTF_8));
        String line;
        while ((line=reader.readLine())!=null) {
            try { stage="protocol"; if(line.length()>1048576) throw new IllegalArgumentException(); request(JsonParser.parseString(line).getAsJsonObject()); }
            catch(Exception error) {JsonObject e=event("error");e.addProperty("stage",stage);
                boolean network=false;
                for(Throwable cause=error; cause!=null; cause=cause.getCause()) {
                    if(cause instanceof java.io.IOException) network=true;
                    if(cause instanceof net.lenni0451.commons.httpclient.exceptions.HttpRequestException) {
                        e.addProperty("status",((net.lenni0451.commons.httpclient.exceptions.HttpRequestException) cause).getResponse().getStatusCode()); network=false; break;
                    }
                }
                e.addProperty("network",network);
                e.addProperty("message",error instanceof IllegalArgumentException?"Malformed request or missing client_id":"Sign-in failed. Check account ownership, network, and MSA client configuration.");emit(e);}
        }
    }
}
