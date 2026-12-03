package io.github.super8daw.super8;

import android.app.NativeActivity;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;

import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * SUPER8 is written in Rust (libsuper8daw.so, started by NativeActivity).
 * This class only adds what NativeActivity can't do on its own: the system
 * file pickers (Storage Access Framework), copying picked files, the soft
 * keyboard, keep-screen-on and full-screen mode. Rust calls these methods
 * over JNI (see src/platform/android.rs).
 */
public class MainActivity extends NativeActivity {
    static {
        // Load the library here too, so the native* methods below resolve.
        System.loadLibrary("super8daw");
    }

    private static native void nativeFileResult(int id, String uri);
    private static native void nativeSetPaused(boolean paused);

    private static final int REQ_OPEN = 7001;
    private static final int REQ_SAVE = 7002;
    private int pendingId = -1;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        goFullScreen();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) goFullScreen();
    }

    @Override
    protected void onPause() {
        nativeSetPaused(true);
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        nativeSetPaused(false);
    }

    @SuppressWarnings("deprecation")
    private void goFullScreen() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController c = getWindow().getInsetsController();
            if (c != null) {
                c.hide(WindowInsets.Type.systemBars());
                c.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        }
    }

    // ------------------------------------------------------------ file pickers

    /** Open any file; Rust checks what it is. */
    public void pickOpen(final int id) {
        runOnUiThread(() -> {
            pendingId = id;
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                    | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                    | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
            try {
                startActivityForResult(i, REQ_OPEN);
            } catch (Exception e) {
                pendingId = -1;
                nativeFileResult(id, null);
            }
        });
    }

    /** Ask where to create a new file. */
    public void pickSave(final int id, final String name, final String mime) {
        runOnUiThread(() -> {
            pendingId = id;
            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType(mime);
            i.putExtra(Intent.EXTRA_TITLE, name);
            try {
                startActivityForResult(i, REQ_SAVE);
            } catch (Exception e) {
                pendingId = -1;
                nativeFileResult(id, null);
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQ_OPEN && requestCode != REQ_SAVE) return;
        int id = pendingId;
        pendingId = -1;
        String result = null;
        if (resultCode == RESULT_OK && data != null && data.getData() != null) {
            Uri uri = data.getData();
            // keep access after a restart (for SAVE and OPEN RECENT)
            int flags = data.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            try {
                getContentResolver().takePersistableUriPermission(uri, flags);
            } catch (Exception ignored) {
            }
            result = uri.toString();
        }
        nativeFileResult(id, result);
    }

    // ------------------------------------------------------------ file access (returns null or an error)

    public String copyUriToFile(String uri, String path) {
        try (InputStream in = getContentResolver().openInputStream(Uri.parse(uri));
             OutputStream out = new FileOutputStream(path)) {
            if (in == null) return "can't open the file";
            copy(in, out);
            return null;
        } catch (Exception e) {
            return String.valueOf(e.getMessage());
        }
    }

    public String copyFileToUri(String path, String uri) {
        Uri u = Uri.parse(uri);
        OutputStream out = null;
        try {
            try {
                out = getContentResolver().openOutputStream(u, "wt"); // truncate
            } catch (Exception e) {
                out = getContentResolver().openOutputStream(u, "w");
            }
            if (out == null) return "can't write the file";
            try (InputStream in = new FileInputStream(path)) {
                copy(in, out);
            }
            out.close();
            return null;
        } catch (Exception e) {
            return String.valueOf(e.getMessage());
        }
    }

    public String displayName(String uri) {
        try (Cursor c = getContentResolver().query(Uri.parse(uri), new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) return c.getString(0);
        } catch (Exception ignored) {
        }
        return null;
    }

    private static void copy(InputStream in, OutputStream out) throws java.io.IOException {
        byte[] buf = new byte[65536];
        int n;
        while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
        out.flush();
    }

    // ------------------------------------------------------------ keyboard / screen

    public void showKeyboard(final boolean show) {
        runOnUiThread(() -> {
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            View v = getWindow().getDecorView();
            if (imm == null) return;
            if (show) {
                v.requestFocus();
                imm.showSoftInput(v, 0);
            } else {
                imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
            }
        });
    }

    public void setKeepScreenOn(final boolean on) {
        runOnUiThread(() -> {
            if (on) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        });
    }
}
