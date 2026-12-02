package dev.orchester.mobile;

import static org.junit.Assert.*;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.SystemClock;
import android.webkit.WebView;
import androidx.lifecycle.Lifecycle;
import androidx.test.core.app.ActivityScenario;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicReference;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;

/** Exercises the installed WebView bridge, Android Keystore and native HTTP stack. */
@RunWith(AndroidJUnit4.class)
public class NativeBridgeTest {
    private static final String KEY = "native-qa-device";
    private static final String OTHER_KEY = "native-qa-other-device";
    private static final String TOKEN = "native-qa-only-token-not-a-real-credential";
    private static final String NAV_BUTTON_SELECTOR = "nav[aria-label='主导航'] button";
    private static final long ACTIVITY_ACTION_TIMEOUT_SECONDS = 15;
    private static final long JAVASCRIPT_TIMEOUT_SECONDS = 10;

    @Test
    public void systemBackReturnsFromChildPagesAndSerializesRapidTabChanges() throws Exception {
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(MainActivity.class)) {
            awaitBridge(app);
            clickButton(app, NAV_BUTTON_SELECTOR, "设置");
            awaitHeading(app, "设置");
            for (String page : new String[] {"选择你的配色", "电脑设备", "关于 Orchester"}) {
                clickButton(app, ".list-row", page);
                awaitHeading(app, page.equals("选择你的配色") ? "主题" : page.equals("电脑设备") ? page : "关于");
                onActivity(app,
                    activity -> activity.getOnBackPressedDispatcher().onBackPressed(),
                    "pressing Android back from " + page);
                awaitHeading(app, "设置");
            }

            clickButton(app, ".list-row", "选择你的配色");
            awaitHeading(app, "主题");
            CountDownLatch rapidCompleted = new CountDownLatch(1);
            AtomicReference<String> rapidResult = new AtomicReference<>();
            onActivity(app, activity -> {
                activity.getOnBackPressedDispatcher().onBackPressed();
                requireWebView(activity).evaluateJavascript(
                    clickByTextScript(NAV_BUTTON_SELECTOR, "任务") + "; "
                        + clickByTextScript(NAV_BUTTON_SELECTOR, "项目"),
                    value -> {
                        rapidResult.set(value);
                        rapidCompleted.countDown();
                    });
            }, "pressing Android back while switching tabs");
            assertTrue("Rapid tab JavaScript timed out", rapidCompleted.await(JAVASCRIPT_TIMEOUT_SECONDS, TimeUnit.SECONDS));
            assertNotNull("Rapid tab JavaScript returned a null callback value", rapidResult.get());
            assertEquals("Rapid tab buttons were not both found", "true", rapidResult.get());
            awaitHeading(app, "项目");
        }
    }

    private void awaitHeading(ActivityScenario<MainActivity> app, String expected) throws Exception {
        long deadline = SystemClock.elapsedRealtime() + 10000;
        while (SystemClock.elapsedRealtime() < deadline) {
            if (evaluate(app, "document.querySelector('h1')?.textContent").equals(JSONObject.quote(expected))) return;
            SystemClock.sleep(50);
        }
        fail("UI did not reach heading " + expected);
    }

    @Test
    public void themeChangesAllSurfacesAndSurvivesActivityRecreation() throws Exception {
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(MainActivity.class)) {
            awaitBridge(app);
            String previous = evaluate(app, "localStorage.getItem('orchester.theme')");
            try {
                clickButton(app, NAV_BUTTON_SELECTOR, "设置");
                awaitHeading(app, "设置");
                clickButton(app, ".list-row", "选择你的配色");
                awaitHeading(app, "主题");
                awaitThemeButtons(app);
                clickButton(app, ".theme-option", "海盐");
                assertEquals("\"sea\"", evaluate(app, "document.documentElement.dataset.theme"));
                assertEquals("\"#0e181a\"", evaluate(app, "getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()"));
                assertEquals("\"sea\"", evaluate(app, "localStorage.getItem('orchester.theme')"));
                recreateAndAwaitBridge(app);
                assertEquals("\"sea\"", evaluate(app, "document.documentElement.dataset.theme"));
            } finally {
                evaluate(app, previous.equals("null") ? "localStorage.removeItem('orchester.theme')" : "localStorage.setItem('orchester.theme'," + previous + ")");
            }
        }
    }

    private void awaitThemeButtons(ActivityScenario<MainActivity> app) throws Exception {
        long deadline = SystemClock.elapsedRealtime() + 10000;
        while (SystemClock.elapsedRealtime() < deadline) {
            if (evaluate(app, "document.querySelectorAll('.theme-option').length").equals("6")) return;
            SystemClock.sleep(100);
        }
        fail("Theme page did not render six choices");
    }

    @Test
    public void credentialsSurviveRecreationAndAreEncryptedAtRest() throws Exception {
        Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
        assertEquals("dev.orchester.mobile", context.getPackageName());
        SharedPreferences preferences = context.getSharedPreferences("remote_credentials", Context.MODE_PRIVATE);
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(MainActivity.class)) {
            awaitBridge(app);
            assertEquals("true", evaluate(app, "document.querySelector('nav[aria-label=主导航]') !== null"));
            call(app, "Capacitor.Plugins.Credentials.set({key:" + JSONObject.quote(KEY) + ",value:" + JSONObject.quote(TOKEN) + "})");
            String encrypted = preferences.getString(KEY, null);
            assertNotNull(encrypted);
            assertFalse(encrypted.contains(TOKEN));
            assertTrue("Stored record has nonce and ciphertext", encrypted.contains(":"));

            recreateAndAwaitBridge(app);
            assertEquals(TOKEN, call(app, "Capacitor.Plugins.Credentials.get({key:" + JSONObject.quote(KEY) + "})").getString("value"));

            // AES-GCM associated data must bind a credential to its device key.
            assertTrue(preferences.edit().putString(OTHER_KEY, encrypted).commit());
            JSONObject result = call(app, "Capacitor.Plugins.Credentials.get({key:" + JSONObject.quote(OTHER_KEY) + "})"
                + ".then(() => ({rejected:false}), () => ({rejected:true}))");
            assertTrue("Moving ciphertext to another device must fail", result.getBoolean("rejected"));

            call(app, "Capacitor.Plugins.Credentials.remove({key:" + JSONObject.quote(KEY) + "})");
            assertTrue(call(app, "Capacitor.Plugins.Credentials.get({key:" + JSONObject.quote(KEY) + "})").isNull("value"));
            assertFalse(preferences.contains(KEY));
        } finally {
            assertTrue(preferences.edit().remove(KEY).remove(OTHER_KEY).commit());
        }
    }

    @Test
    public void nativeHttpCanReachCleartextServerWithBearerHeaderWithoutCors() throws Exception {
        try (ServerSocket server = new ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"));
             ActivityScenario<MainActivity> app = ActivityScenario.launch(MainActivity.class)) {
            server.setSoTimeout(30000);
            FutureTask<String> request = new FutureTask<>(() -> {
                try (Socket socket = server.accept()) {
                    socket.setSoTimeout(15000);
                    BufferedReader reader = new BufferedReader(new InputStreamReader(socket.getInputStream(), StandardCharsets.UTF_8));
                    StringBuilder headers = new StringBuilder();
                    for (String line; (line = reader.readLine()) != null && !line.isEmpty();) {
                        headers.append(line).append('\n');
                    }
                    byte[] body = "{\"device\":\"native-qa\"}".getBytes(StandardCharsets.UTF_8);
                    String response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: "
                        + body.length + "\r\nConnection: close\r\n\r\n";
                    socket.getOutputStream().write(response.getBytes(StandardCharsets.UTF_8));
                    socket.getOutputStream().write(body);
                    socket.getOutputStream().flush();
                    return headers.toString();
                }
            });
            Thread responder = new Thread(request, "native-qa-http");
            responder.setDaemon(true);
            responder.start();
            awaitBridge(app);
            JSONObject response = call(app, "Capacitor.Plugins.CapacitorHttp.request({method:'GET',url:"
                + JSONObject.quote("http://127.0.0.1:" + server.getLocalPort() + "/remote/v1/info")
                + ",headers:{Authorization:'Bearer native-qa'},connectTimeout:10000,readTimeout:10000})");
            assertEquals(200, response.getInt("status"));
            assertEquals("native-qa", response.getJSONObject("data").getString("device"));
            String headers = request.get(15, TimeUnit.SECONDS);
            assertTrue(headers.startsWith("GET /remote/v1/info HTTP/1.1\n"));
            assertTrue(headers.toLowerCase(java.util.Locale.ROOT).contains("authorization: bearer native-qa\n"));
        }
    }

    private void awaitBridge(ActivityScenario<MainActivity> app) throws Exception {
        Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
        assertNotNull("Instrumentation did not provide a target context", context);
        assertEquals("NativeBridgeTest requires the Orchester target package",
            "dev.orchester.mobile", context.getPackageName());
        assertEquals("MainActivity is not resumed; the test device is not in a runnable UI state",
            Lifecycle.State.RESUMED, app.getState());
        long deadline = SystemClock.elapsedRealtime() + 30000;
        while (SystemClock.elapsedRealtime() < deadline) {
            if (evaluate(app, "Boolean(window.Capacitor?.Plugins?.Credentials && window.Capacitor?.Plugins?.CapacitorHttp && document.querySelector('#app')?.textContent && document.readyState === 'complete')").equals("true")) return;
            SystemClock.sleep(100);
        }
        fail("Packaged app did not register its native bridge within 30 seconds");
    }

    private void recreateAndAwaitBridge(ActivityScenario<MainActivity> app) throws Exception {
        app.recreate();
        assertEquals("MainActivity was not resumed after recreation; the test device is not in a runnable UI state",
            Lifecycle.State.RESUMED, app.getState());
        awaitBridge(app);
    }

    private JSONObject call(ActivityScenario<MainActivity> app, String expression) throws Exception {
        evaluate(app, "window.__nativeQaResult = undefined; Promise.resolve().then(() => (" + expression
            + ")).then(value => {window.__nativeQaResult = {ok:true,value:value ?? {}}}, error => {window.__nativeQaResult = {ok:false,error:String(error)}}); void 0");
        long deadline = SystemClock.elapsedRealtime() + 30000;
        while (SystemClock.elapsedRealtime() < deadline) {
            String result = evaluate(app, "window.__nativeQaResult ?? null");
            if (!result.equals("null")) {
                JSONObject parsed = new JSONObject(result);
                assertTrue("Native bridge rejected: " + parsed.optString("error"), parsed.getBoolean("ok"));
                return parsed.getJSONObject("value");
            }
            SystemClock.sleep(100);
        }
        throw new AssertionError("Native bridge call timed out");
    }

    private String evaluate(ActivityScenario<MainActivity> app, String script) throws Exception {
        CountDownLatch completed = new CountDownLatch(1);
        AtomicReference<String> result = new AtomicReference<>();
        onActivity(app, activity -> {
            WebView webView = requireWebView(activity);
            webView.evaluateJavascript(script, value -> {
                result.set(value);
                completed.countDown();
            });
        }, "evaluating JavaScript");
        assertTrue("WebView JavaScript timed out", completed.await(JAVASCRIPT_TIMEOUT_SECONDS, TimeUnit.SECONDS));
        assertNotNull("WebView evaluateJavascript returned a null callback value", result.get());
        return result.get();
    }

    private void clickButton(ActivityScenario<MainActivity> app, String selector, String text) throws Exception {
        assertEquals("Button not found by text: " + text, "true", evaluate(app, clickByTextScript(selector, text)));
    }

    private String clickByTextScript(String selector, String text) {
        return "(() => { const button = Array.from(document.querySelectorAll(" + JSONObject.quote(selector) + "))"
            + ".find(candidate => candidate.textContent.trim().includes(" + JSONObject.quote(text) + "));"
            + " if (!button) return false; button.click(); return true; })()";
    }

    private void onActivity(ActivityScenario<MainActivity> app,
            ActivityScenario.ActivityAction<MainActivity> action, String description) throws Exception {
        FutureTask<Void> operation = new FutureTask<>(() -> {
            app.onActivity(action);
            return null;
        });
        Thread runner = new Thread(operation, "native-qa-onActivity");
        runner.setDaemon(true);
        runner.start();
        try {
            operation.get(ACTIVITY_ACTION_TIMEOUT_SECONDS, TimeUnit.SECONDS);
        } catch (TimeoutException timeout) {
            operation.cancel(true);
            fail("ActivityScenario.onActivity did not return within " + ACTIVITY_ACTION_TIMEOUT_SECONDS
                + " seconds while " + description + "; the app or device main thread is unresponsive");
        } catch (ExecutionException failure) {
            Throwable cause = failure.getCause();
            if (cause instanceof Error) throw (Error) cause;
            if (cause instanceof Exception) throw (Exception) cause;
            throw new AssertionError("Activity action failed while " + description, cause);
        }
    }

    private static WebView requireWebView(MainActivity activity) {
        assertNotNull("MainActivity bridge is unavailable", activity.getBridge());
        WebView webView = activity.getBridge().getWebView();
        assertNotNull("MainActivity WebView is unavailable", webView);
        return webView;
    }
}
