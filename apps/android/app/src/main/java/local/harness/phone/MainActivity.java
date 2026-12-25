package local.harness.phone;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Insets;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import com.google.zxing.client.android.Intents;
import com.journeyapps.barcodescanner.CaptureActivity;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;
import org.json.JSONObject;

/** The desktop app's pages in a web view, and the few things they ask of the phone. */
public final class MainActivity extends Activity {
    /** Not a place on the network: every page comes out of the app, and nothing else is loaded. */
    private static final String HOST = "desk.invalid";
    private static final String POLICY = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'";
    private static final Map<String, String> TYPES =
            Map.of("html", "text/html", "js", "text/javascript", "css", "text/css", "json", "application/json");
    private static final int SCAN = 1;

    /** On the screen: the page shows what waits, so {@link Watch} has nothing to tell. False behind a lock screen. */
    static volatile boolean shown;

    private final ExecutorService work = Executors.newFixedThreadPool(4);
    private WebView view;
    private Kept kept;
    /** The question of the page that the camera will answer. 0: none. */
    private int scanning;

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        kept = new Kept(this);
        // For device-test.mjs. A release build is not debuggable.
        WebView.setWebContentsDebuggingEnabled((getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0);
        view = new WebView(this);
        view.setBackgroundColor(getColor(R.color.ground));
        view.getSettings().setJavaScriptEnabled(true);
        view.getSettings().setDomStorageEnabled(true);
        view.getSettings().setAllowContentAccess(false);
        view.setWebChromeClient(new WebChromeClient());
        view.setWebViewClient(new Pages());
        view.addJavascriptInterface(new Bridge(), "Phone");
        FrameLayout frame = new FrameLayout(this);
        frame.setBackgroundColor(getColor(R.color.ground));
        frame.addView(view);
        frame.setOnApplyWindowInsetsListener((at, insets) -> {
            Insets bars = insets.getInsets(
                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            at.setPadding(bars.left, bars.top, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });
        setContentView(frame);
        view.loadUrl("https://" + HOST + "/phone.html");
    }

    @Override
    protected void onStart() {
        super.onStart();
        shown = true;
    }

    @Override
    protected void onStop() {
        shown = false;
        super.onStop();
    }

    @Override
    protected void onResume() {
        super.onResume();
        Watch.quiet(this);
    }

    @Override
    protected void onDestroy() {
        work.shutdown();
        view.destroy();
        super.onDestroy();
    }

    /** Back leaves the page of a task before it leaves the app. */
    @SuppressLint("GestureBackNavigation")
    @Override
    public void onBackPressed() {
        view.evaluateJavascript("(() => { const back = document.querySelector('[data-key=back]'); back?.click(); return !!back })()",
                wentBack -> { if (!"true".equals(wentBack)) finish(); });
    }

    // --- what the page asks ----------------------------------------------------------------

    private final class Bridge {
        /** Runs on a thread of the web view's. */
        @JavascriptInterface
        public void invoke(int id, String command, String given) {
            work.execute(() -> {
                try {
                    JSONObject with = new JSONObject(given);
                    switch (command) {
                        case "scan" -> runOnUiThread(() -> scan(id));
                        case "pair" -> pair(id, with);
                        case "leave" -> leave(id);
                        case "board" -> answer(id, true, board());
                        case "decide" -> decide(id, with);
                        case "evidence", "handoff" -> answer(id, true, Link.ask(computer(), command, with));
                        default -> throw new Link.Problem("failed", command);
                    }
                } catch (Link.Problem problem) {
                    refuse(id, problem.kind, problem.getMessage());
                } catch (JSONException error) {
                    refuse(id, "failed", error.getMessage());
                }
            });
        }
    }

    private Link.Computer computer() throws Link.Problem {
        Link.Computer computer = kept.computer();
        if (computer == null) throw new Link.Problem("unpaired", "");
        return computer;
    }

    /** A reading, as the desktop window gets it: a board, or what is wrong. */
    private String board() throws JSONException {
        try {
            String reading = Link.ask(computer(), "board", new JSONObject());
            kept.newOn(new JSONObject(reading)); // On the screen now: no notification for these.
            return reading;
        } catch (Link.Problem problem) {
            if (problem.kind.equals("unpaired")) { // Removed on the computer.
                kept.forget();
                Watch.stop(this);
            }
            return new JSONObject().put("problem", said(problem.kind, problem.getMessage())).toString();
        }
    }

    private void pair(int id, JSONObject with) throws Link.Problem, JSONException {
        kept.pairedWith(Link.pair(with.getString("address"), with.getString("code"), Build.MODEL));
        Watch.start(this);
        answer(id, true, "null");
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            runOnUiThread(() -> requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0));
        }
    }

    private void leave(int id) throws JSONException {
        try {
            Link.ask(computer(), "leave", new JSONObject());
        } catch (Link.Problem problem) {
            // Out of reach: the computer still lists this phone, whose token is gone.
        }
        kept.forget();
        Watch.stop(this);
        answer(id, true, "null");
    }

    /** A refusal goes straight through. An approval first asks whose hand the phone is in. */
    private void decide(int id, JSONObject with) throws Link.Problem, JSONException {
        Link.Computer computer = computer();
        if (!with.getBoolean("approve")) {
            answer(id, true, Link.ask(computer, "decide", with));
            return;
        }
        if (!getSystemService(KeyguardManager.class).isDeviceSecure()) {
            throw new Link.Problem("failed", getString(R.string.no_lock));
        }
        String what = with.optString("what");
        runOnUiThread(() -> new BiometricPrompt.Builder(this)
                .setTitle(getString(R.string.confirm))
                .setDescription(what)
                .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG
                        | BiometricManager.Authenticators.DEVICE_CREDENTIAL)
                .build()
                .authenticate(new CancellationSignal(), work, new BiometricPrompt.AuthenticationCallback() {
                    @Override
                    public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult result) {
                        try {
                            answer(id, true, Link.ask(computer, "decide", with));
                        } catch (Link.Problem problem) {
                            refuse(id, problem.kind, problem.getMessage());
                        }
                    }

                    @Override
                    public void onAuthenticationError(int code, CharSequence why) {
                        refuse(id, "failed", getString(R.string.not_confirmed));
                    }
                }));
    }

    private void scan(int id) {
        scanning = id;
        startActivityForResult(new Intent(this, CaptureActivity.class)
                .setAction(Intents.Scan.ACTION)
                .putExtra(Intents.Scan.FORMATS, "QR_CODE")
                .putExtra(Intents.Scan.PROMPT_MESSAGE, getString(R.string.scan))
                .putExtra(Intents.Scan.BEEP_ENABLED, false)
                .putExtra(Intents.Scan.ORIENTATION_LOCKED, false), SCAN);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != SCAN || scanning == 0) return;
        int id = scanning;
        scanning = 0;
        String text = result == RESULT_OK && data != null ? data.getStringExtra(Intents.Scan.RESULT) : null;
        if (text == null) { // Nothing scanned: nothing to say.
            refuse(id, "cancelled", "");
            return;
        }
        try {
            answer(id, true, Link.scanned(text).toString());
        } catch (Link.Problem | JSONException error) {
            refuse(id, "failed", getString(R.string.not_ours));
        }
    }

    private static JSONObject said(String kind, String text) throws JSONException {
        return new JSONObject().put("kind", kind).put("text", text == null ? "" : text);
    }

    private void refuse(int id, String kind, String text) {
        try {
            answer(id, false, said(kind, text).toString());
        } catch (JSONException error) {
            throw new IllegalStateException(error);
        }
    }

    /** {@code json} travels as a string: what a record says is never read as a script. */
    private void answer(int id, boolean ok, String json) {
        String call = "answered(" + id + "," + ok + ",JSON.parse(" + JSONObject.quote(json).replace("\u2028", "\\u2028").replace("\u2029", "\\u2029") + "))";
        runOnUiThread(() -> { if (!isDestroyed()) view.evaluateJavascript(call, null); });
    }

    // --- the pages -------------------------------------------------------------------------

    private final class Pages extends WebViewClient {
        /** The system may end the web view's process, to free memory for one. The page is only a view: draw it anew. */
        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            recreate();
            return true;
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            return true;
        }

        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            String path = request.getUrl().getPath();
            String name = path == null ? "" : path.substring(path.lastIndexOf('/') + 1);
            String type = TYPES.get(name.substring(name.lastIndexOf('.') + 1));
            if (HOST.equals(request.getUrl().getHost()) && type != null) {
                try {
                    InputStream file = getAssets().open(name);
                    return new WebResourceResponse(type, "utf-8", 200, "OK", Map.of("Content-Security-Policy", POLICY), file);
                } catch (IOException error) {
                    // Not one of ours: below.
                }
            }
            return new WebResourceResponse("text/plain", "utf-8", 404, "Not here", Map.of(), new ByteArrayInputStream(new byte[0]));
        }
    }
}
