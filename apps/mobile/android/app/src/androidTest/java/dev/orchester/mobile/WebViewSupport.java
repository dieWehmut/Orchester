package dev.orchester.mobile;

import static org.junit.Assert.*;

import android.content.Context;
import android.os.SystemClock;
import android.webkit.WebView;
import androidx.lifecycle.Lifecycle;
import androidx.test.core.app.ActivityScenario;
import androidx.test.platform.app.InstrumentationRegistry;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicReference;

/** Bounded main-thread access to the installed app's Capacitor WebView. */
final class WebViewSupport {
    private WebViewSupport() {}

    private static final long ACTIVITY_ACTION_TIMEOUT_SECONDS = 15;
    static final long JAVASCRIPT_TIMEOUT_SECONDS = 10;

    static void awaitBridge(ActivityScenario<MainActivity> app) throws Exception {
        Context context = InstrumentationRegistry.getInstrumentation().getTargetContext();
        assertNotNull("Instrumentation did not provide a target context", context);
        assertEquals("WebView tests require the Orchester target package",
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

    static String evaluate(ActivityScenario<MainActivity> app, String script) throws Exception {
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

    static void onActivity(ActivityScenario<MainActivity> app,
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

    static WebView requireWebView(MainActivity activity) {
        assertNotNull("MainActivity bridge is unavailable", activity.getBridge());
        WebView webView = activity.getBridge().getWebView();
        assertNotNull("MainActivity WebView is unavailable", webView);
        return webView;
    }
}
