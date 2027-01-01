package io.github.localdesktop.arcade;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.view.DisplayCutout;
import android.view.HapticFeedbackConstants;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.InputMethodManager;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;

/** What Android allows only on the thread of the activity. The rest is in Rust. */
public class Main extends NativeActivity {
    @Override
    protected void onCreate(Bundle state) {
        // Android starts it with the same files again when the user comes back later.
        boolean isOld = (getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0;
        if (state == null && !isOld) {
            take(getIntent());
        }
        super.onCreate(state);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        take(intent);
    }

    /** Lets the user choose files. */
    void pick() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        startActivityForResult(intent, 1);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (result == RESULT_OK && data != null) {
            take(data);
        }
    }

    /** Writes down the addresses of its files, for Rust to read when the app resumes. */
    private void take(Intent intent) {
        StringBuilder all = new StringBuilder();
        ClipData files = intent.getClipData();
        for (int index = 0; files != null && index < files.getItemCount(); index++) {
            if (files.getItemAt(index).getUri() != null) {
                all.append(files.getItemAt(index).getUri()).append('\n');
            }
        }
        if (all.length() == 0 && intent.getData() != null) {
            all.append(intent.getData()).append('\n');
        }
        if (all.length() == 0) {
            return;
        }
        try (FileOutputStream out = new FileOutputStream(new File(getFilesDir(), "picked"), true)) {
            out.write(all.toString().getBytes("UTF-8"));
        } catch (IOException error) {
            android.util.Log.e("localarcade", "taking a file", error);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            useWholeScreen(getWindow());
        }
    }

    static void useWholeScreen(Window window) {
        View view = window.getDecorView();
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController bars = view.getWindowInsetsController();
            bars.setSystemBarsBehavior(
                    WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            view.setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_STABLE);
        }
    }

    /** Shows a page of the website. */
    void read(final String page) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                new Reader(Main.this, page).show();
            }
        });
    }

    void keyboard(final boolean show) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                setKeyboard(show);
            }
        });
    }

    void capture(final boolean on) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                View view = getWindow().getDecorView();
                if (on) {
                    view.requestPointerCapture();
                } else {
                    view.releasePointerCapture();
                }
            }
        });
    }

    /** Rust gets to know what is connected once it is ready for that. */
    void watch() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                // The activity loaded it, but not for the methods of these classes.
                System.loadLibrary("localarcade");
                Controllers.watch(Main.this);
                Monitor.watch(Main.this);
            }
        });
    }

    /** A short buzz, if the user has them on. */
    void tick() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                getWindow().getDecorView()
                        .performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
            }
        });
    }

    private void setKeyboard(boolean show) {
        InputMethodManager keyboards =
                (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        View view = getCurrentFocus() != null ? getCurrentFocus() : getWindow().getDecorView();
        if (show) {
            view.requestFocus();
            keyboards.showSoftInput(view, 0);
        } else {
            keyboards.hideSoftInputFromWindow(view.getWindowToken(), 0);
        }
    }

    /** What a camera or a round corner takes of each side, and whether the keyboard is there. */
    int[] insets() {
        int[] sides = new int[5];
        WindowInsets insets = getWindow().getDecorView().getRootWindowInsets();
        if (insets == null) {
            return sides;
        }
        if (Build.VERSION.SDK_INT >= 28 && insets.getDisplayCutout() != null) {
            DisplayCutout cutout = insets.getDisplayCutout();
            sides[0] = cutout.getSafeInsetLeft();
            sides[1] = cutout.getSafeInsetTop();
            sides[2] = cutout.getSafeInsetRight();
            sides[3] = cutout.getSafeInsetBottom();
        }
        sides[4] = Build.VERSION.SDK_INT < 30 || insets.isVisible(WindowInsets.Type.ime()) ? 1 : 0;
        return sides;
    }
}
