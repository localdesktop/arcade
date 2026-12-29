package io.github.localdesktop.arcade;

import android.app.Activity;
import android.app.Presentation;
import android.content.Context;
import android.hardware.display.DisplayManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Display;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.WindowManager;

/** An external display that is connected, for `monitor.rs`, while the phone has the controls. */
final class Monitor implements DisplayManager.DisplayListener {
    private final Activity activity;
    private final DisplayManager displays;
    private Screen shown;

    private Monitor(Activity activity) {
        this.activity = activity;
        displays = (DisplayManager) activity.getSystemService(Context.DISPLAY_SERVICE);
    }

    static void watch(Activity activity) {
        Monitor watcher = new Monitor(activity);
        watcher.displays.registerDisplayListener(watcher, new Handler(Looper.getMainLooper()));
        watcher.update();
    }

    private void update() {
        Display found = null;
        for (Display it : displays.getDisplays(DisplayManager.DISPLAY_CATEGORY_PRESENTATION)) {
            // That of scrcpy shows an app that somebody tests.
            if (found == null && it.isValid() && !"scrcpy".equals(it.getName())) {
                found = it;
            }
        }
        if (shown != null) {
            if (found != null && found.getDisplayId() == shown.getDisplay().getDisplayId()) {
                return;
            }
            shown.dismiss();
            shown = null;
        }
        if (found == null || activity.isFinishing()) {
            return;
        }
        try {
            shown = new Screen(activity, found);
            shown.show();
        } catch (WindowManager.InvalidDisplayException error) {
            // It is gone already.
            shown = null;
        }
    }

    @Override
    public void onDisplayAdded(int id) {
        update();
    }

    @Override
    public void onDisplayRemoved(int id) {
        update();
    }

    @Override
    public void onDisplayChanged(int id) {}

    private static final class Screen extends Presentation implements SurfaceHolder.Callback {
        Screen(Context context, Display display) {
            super(context, display);
        }

        @Override
        protected void onCreate(Bundle state) {
            super.onCreate(state);
            setCancelable(false);
            // Keys, controllers and the mouse stay with the activity.
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                    | WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE);
            SurfaceView view = new SurfaceView(getContext());
            view.getHolder().addCallback(this);
            setContentView(view);
        }

        @Override
        public void surfaceCreated(SurfaceHolder holder) {}

        @Override
        public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
            nativeOnChanged(holder.getSurface());
        }

        @Override
        public void surfaceDestroyed(SurfaceHolder holder) {
            nativeOnChanged(null);
        }
    }

    private static native void nativeOnChanged(Surface surface);
}
