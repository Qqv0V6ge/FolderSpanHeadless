import java.nio.file.Path;
import java.security.KeyPairGenerator;
import java.util.List;
import org.apache.sshd.common.config.keys.PublicKeyEntry;
import org.apache.sshd.common.file.virtualfs.VirtualFileSystemFactory;
import org.apache.sshd.common.keyprovider.KeyPairProvider;
import org.apache.sshd.server.SshServer;
import org.apache.sshd.sftp.SftpModuleProperties;
import org.apache.sshd.sftp.server.SftpSubsystemFactory;

/** Isolated real Apache server; forced versions exercise the pinned production client's codecs. */
class SftpVersionPeer {
    public static void main(String[] args) throws Exception {
        var key = KeyPairGenerator.getInstance("RSA").generateKeyPair();
        var server = SshServer.setUpDefaultServer();
        server.setHost("127.0.0.1");
        server.setPort(0);
        server.setKeyPairProvider(KeyPairProvider.wrap(key));
        server.setPasswordAuthenticator((user, password, session) ->
            user.equals("alice") && password.equals("secret"));
        server.setFileSystemFactory(new VirtualFileSystemFactory(Path.of(args[0])));
        server.setSubsystemFactories(List.of(new SftpSubsystemFactory.Builder().build()));
        SftpModuleProperties.SFTP_VERSION.set(server, Integer.parseInt(args[1]));
        try {
            server.start();
            System.out.printf("{\"port\":%d,\"knownHosts\":\"[127.0.0.1]:%d %s\"}%n",
                server.getPort(), server.getPort(), PublicKeyEntry.toString(key.getPublic()));
            System.out.flush();
            System.in.read();
        } finally {
            server.stop(true);
        }
    }
}
