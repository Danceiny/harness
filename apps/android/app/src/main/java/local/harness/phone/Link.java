package local.harness.phone;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.util.Locale;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;
import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The line to the desktop app; its other end is {@code apps/desktop/src/phone.rs}. One TLS connection carries
 * one question. There is no authority to vouch for the computer's certificate: pairing proves it by the code on
 * the screen, and from then on only that certificate is accepted.
 */
final class Link {
    static final int PORT = 47600;
    private static final int CONNECT_MS = 5_000;
    /** The CLI behind the desktop app has a minute to answer. */
    private static final int ANSWER_MS = 70_000;
    private static final int LONGEST = 16 * 1024 * 1024;

    /** Where a computer is, how it is known, and what this phone is known by. */
    record Computer(String host, int port, String print, String token) {}

    record Address(String host, int port) {}

    /** What the page shows: {@code kind} chooses the words. */
    static final class Problem extends Exception {
        final String kind;

        Problem(String kind, String text) {
            super(text);
            this.kind = kind;
        }
    }

    private Link() {}

    /** {@code host}, or {@code host:port}. */
    static Address address(String text) throws Problem {
        String[] parts = text.trim().split(":", -1);
        try {
            int port = parts.length == 1 ? PORT : Integer.parseInt(parts[1]);
            if (parts.length <= 2 && !parts[0].isEmpty() && port > 0 && port < 65536) return new Address(parts[0], port);
        } catch (NumberFormatException error) {
            // Said below.
        }
        throw new Problem("away", text);
    }

    /** {@code harness-phone:<address>/<code>}. */
    static JSONObject scanned(String text) throws Problem, JSONException {
        String[] parts = text.startsWith("harness-phone:") ? text.substring(14).split("/", -1) : new String[0];
        if (parts.length != 2) throw new Problem("failed", text);
        address(parts[0]);
        return new JSONObject().put("address", parts[0]).put("code", parts[1]);
    }

    /** As typed: with dashes or spaces, in either case. */
    static String code(String text) {
        return text.replaceAll("[\\s-]", "").toUpperCase(Locale.ROOT);
    }

    static Computer pair(String typedAddress, String typedCode, String name) throws Problem {
        Address address = address(typedAddress);
        String code = code(typedCode);
        byte[] random = new byte[32];
        new SecureRandom().nextBytes(random);
        String ours = hex(random);
        try (Line line = new Line(address.host(), address.port(), null)) {
            line.say(new JSONObject().put("pair", new JSONObject().put("nonce", ours).put("name", name)));
            JSONObject hello = line.hear();
            if (hello.has("unpaired")) throw new Problem("unpaired", "");
            String theirs = hello.getString("nonce");
            // The computer proves first. One that does not know the code gets nothing from this phone.
            String expected = prove(code, "computer", ours, theirs, line.print);
            if (!same(expected, hello.getString("proof"))) throw new Problem("wrong", "");
            line.say(new JSONObject().put("proof", prove(code, "phone", ours, theirs, line.print)));
            JSONObject answer = line.hear();
            if (answer.has("problem")) throw problem(answer.getJSONObject("problem"));
            String token = answer.getJSONObject("ok").getString("token");
            return new Computer(address.host(), address.port(), line.print, token);
        } catch (IOException error) {
            throw new Problem("away", String.valueOf(error.getMessage()));
        } catch (JSONException error) {
            throw new Problem("failed", String.valueOf(error.getMessage()));
        }
    }

    /** The answer as JSON text. */
    static String ask(Computer computer, String question, JSONObject with) throws Problem {
        try (Line line = new Line(computer.host(), computer.port(), computer.print())) {
            line.say(new JSONObject().put("token", computer.token()).put("ask", question).put("with", with));
            JSONObject answer = line.hear();
            if (answer.has("unpaired")) throw new Problem("unpaired", "");
            if (answer.has("problem")) throw problem(answer.getJSONObject("problem"));
            return answer.isNull("ok") ? "null" : answer.get("ok").toString();
        } catch (IOException error) {
            throw new Problem("away", String.valueOf(error.getMessage()));
        } catch (JSONException error) {
            throw new Problem("failed", String.valueOf(error.getMessage()));
        }
    }

    private static Problem problem(JSONObject said) {
        return new Problem(said.optString("kind", "failed"), said.optString("text"));
    }

    static String prove(String code, String side, String phone, String computer, String print) {
        try {
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(code.getBytes(StandardCharsets.UTF_8), "HmacSHA256"));
            String said = "harness " + side + "\n" + phone + "\n" + computer + "\n" + print;
            return hex(mac.doFinal(said.getBytes(StandardCharsets.UTF_8)));
        } catch (GeneralSecurityException | IllegalArgumentException error) {
            // An empty code is no key. It matches nothing.
            return "";
        }
    }

    static boolean same(String expected, String given) {
        return !expected.isEmpty()
                && MessageDigest.isEqual(expected.getBytes(StandardCharsets.UTF_8), given.getBytes(StandardCharsets.UTF_8));
    }

    static String hex(byte[] bytes) {
        StringBuilder text = new StringBuilder();
        for (byte one : bytes) text.append(String.format(Locale.ROOT, "%02x", one));
        return text.toString();
    }

    private static final class Line implements AutoCloseable {
        private final SSLSocket socket;
        final String print;

        /** {@code expected}: the certificate to accept, or null while pairing, which checks it by the code. */
        Line(String host, int port, String expected) throws IOException {
            Known known = new Known(expected);
            Socket plain = new Socket();
            try {
                plain.connect(new InetSocketAddress(host, port), CONNECT_MS);
                plain.setSoTimeout(ANSWER_MS);
                SSLContext context = SSLContext.getInstance("TLSv1.3");
                context.init(null, new TrustManager[] {known}, null);
                socket = (SSLSocket) context.getSocketFactory().createSocket(plain, host, port, true);
                socket.setEnabledProtocols(new String[] {"TLSv1.3"});
                socket.startHandshake();
            } catch (GeneralSecurityException | IOException | RuntimeException error) {
                plain.close();
                throw error instanceof IOException known2 ? known2 : new IOException(error);
            }
            print = known.seen;
        }

        void say(JSONObject value) throws IOException {
            socket.getOutputStream().write((value + "\n").getBytes(StandardCharsets.UTF_8));
            socket.getOutputStream().flush();
        }

        JSONObject hear() throws IOException, JSONException {
            InputStream in = socket.getInputStream();
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] part = new byte[8192];
            while (true) {
                int read = in.read(part);
                if (read < 0 || all.size() + read > LONGEST) throw new IOException("the answer was cut off");
                all.write(part, 0, read);
                if (part[read - 1] == '\n') return new JSONObject(all.toString("UTF-8"));
            }
        }

        @Override
        public void close() throws IOException {
            socket.close();
        }
    }

    /** One certificate and no other. The handshake itself proves that the computer holds its key. */
    @android.annotation.SuppressLint("CustomX509TrustManager")
    private static final class Known implements X509TrustManager {
        private final String expected;
        String seen = "";

        Known(String expected) {
            this.expected = expected;
        }

        @Override
        public void checkServerTrusted(X509Certificate[] chain, String how) throws CertificateException {
            try {
                seen = hex(MessageDigest.getInstance("SHA-256").digest(chain[0].getEncoded()));
            } catch (GeneralSecurityException error) {
                throw new CertificateException(error);
            }
            if (expected != null && !same(expected, seen)) throw new CertificateException("another computer answered");
        }

        @Override
        public void checkClientTrusted(X509Certificate[] chain, String how) throws CertificateException {
            throw new CertificateException("this is not a server");
        }

        @Override
        public X509Certificate[] getAcceptedIssuers() {
            return new X509Certificate[0];
        }
    }
}
