package io.github.localdesktop.arcade;

import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Color;
import android.os.Build;
import android.view.DisplayCutout;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;

/** The website in the app. The window of the activity belongs to Rust and shows no views. */
final class Reader extends Dialog {
    private final WebView view;

    Reader(final Activity activity, String page) {
        super(activity, android.R.style.Theme_Light_NoTitleBar_Fullscreen);
        view = new WebView(activity);
        view.getSettings().setJavaScriptEnabled(true);
        view.setWebViewClient(new WebViewClient() {
            /** Of links that leave the website. Its arrow leads to the library. */
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                if ("arcade".equals(request.getUrl().getScheme())) {
                    dismiss();
                    return true;
                }
                try {
                    activity.startActivity(new Intent(Intent.ACTION_VIEW, request.getUrl()));
                } catch (ActivityNotFoundException error) {
                    android.util.Log.e("localarcade", "opening a link", error);
                }
                return true;
            }
        });
        view.loadUrl("file:///android_asset/manual/index.html#/" + page);
        setContentView(view);

        // The color of the pages, until they are there and next to a camera.
        int paper = Color.rgb(0xf1, 0xf1, 0xf6);
        view.setBackgroundColor(paper);
        View around = (View) view.getParent();
        around.setBackgroundColor(paper);
        around.setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override
            public WindowInsets onApplyWindowInsets(View around, WindowInsets insets) {
                DisplayCutout cutout = Build.VERSION.SDK_INT < 28 ? null : insets.getDisplayCutout();
                if (cutout != null) {
                    around.setPadding(cutout.getSafeInsetLeft(), cutout.getSafeInsetTop(),
                            cutout.getSafeInsetRight(), cutout.getSafeInsetBottom());
                }
                return insets;
            }
        });
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            Main.useWholeScreen(getWindow());
        }
    }

    @Override
    public void onBackPressed() {
        if (view.canGoBack()) {
            view.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        view.destroy();
    }
}
