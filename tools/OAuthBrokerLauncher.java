import java.util.Arrays;

/** Installs the public distribution hook without modifying the pinned JVM or importing Pro source. */
public final class OAuthBrokerLauncher {
    public static void main(String[] args) {
        com.folderspan.service.network.OfficialStorageAuthorization.INSTANCE.installBroker(args[0]);
        com.folderspan.runtime.MainKt.main(Arrays.copyOfRange(args, 1, args.length));
    }
}
