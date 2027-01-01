package io.github.ihorihorevych.ss2rs;

import android.app.Activity;
import android.app.Application;
import android.app.Fragment;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.UriPermission;
import android.content.pm.ActivityInfo;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.StatFs;
import android.provider.DocumentsContract;
import android.util.Log;

import java.io.File;
import java.io.InputStream;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * The Java half of the game-data import (roadmap T03-007, docs/ANDROID.md).
 *
 * The app has no Java code of its own (a plain NativeActivity), and NativeActivity cannot receive the result of the
 * system's folder picker. So the Rust side (crates/ss2-android/src/import.rs) loads this class from a DEX that is
 * compiled by build.rs and embedded in libss2_android.so (dalvik.system.InMemoryDexClassLoader, API 26), and calls these
 * static methods through JNI.
 *
 * Rules that keep the JNI side simple: every method catches every Throwable and answers with a string or a number
 * (never throws); answers are plain text ("ok" / "err" first, fields separated by tabs, see ss2-import's saf module).
 */
public final class Importer {
    private static final String TAG = "SS2RS";
    private static final int REQUEST_TREE = 0x55A2;
    private static final String FRAGMENT_TAG = "ss2rs-folder-picker";
    /** The read permission of Android 6 to 10 was asked for once (T03-143). */
    private static final String ASKED_READ = "asked-read-storage";

    /** idle | waiting | picked\t<uri> | cancelled | error\t<message>. */
    private static String pick = "idle";
    private static final Object LOCK = new Object();
    private static final Map<Long, InputStream> OPEN = new HashMap<Long, InputStream>();
    private static long nextHandle = 1;
    private static String lastError = "";

    private Importer() {
    }

    // ------------------------------------------------------------------------------------------------------------------
    // The picker

    private static void setPick(String state) {
        synchronized (LOCK) {
            pick = state;
        }
    }

    /** The picker's state; a finished answer is given once, then the state is "idle". */
    public static String pollPick() {
        synchronized (LOCK) {
            String now = pick;
            if (!now.equals("idle") && !now.equals("waiting")) {
                pick = "idle";
            }
            return now;
        }
    }

    /**
     * Show the system's folder picker. Returns "" when it was asked for (the answer comes through pollPick), else why not.
     * Starting a pick drops an answer nobody collected.
     */
    public static String startPick(final Activity activity) {
        try {
            setPick("waiting");
            activity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    try {
                        forgetFragments(activity);
                        turnLikeThePicker(activity);
                        activity.getFragmentManager().beginTransaction()
                                .add(new PickFragment(), FRAGMENT_TAG)
                                .commitAllowingStateLoss();
                    } catch (Throwable t) {
                        Log.w(TAG, "the folder picker could not be started", t);
                        setPick("error\t" + describe(t));
                        turnBack(activity);
                    }
                }
            });
            return "";
        } catch (Throwable t) {
            Log.w(TAG, "the folder picker could not be started", t);
            setPick("idle");
            return describe(t);
        }
    }

    private static int ownOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED;

    /**
     * Lie as the picker will, before it opens. The game is always sideways and the picker mostly is not, so the screen turned
     * while it was loading, and Android's picker then stays empty now and then: it knows the storage already, takes it for loaded
     * and never asks for its folders (T03-125; seen on Android 15).
     */
    private static void turnLikeThePicker(Activity activity) {
        int now = activity.getRequestedOrientation();
        if (now != ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED) {
            ownOrientation = now;
        }
        activity.setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
    }

    private static void turnBack(Activity activity) {
        if (activity != null) {
            activity.setRequestedOrientation(ownOrientation);
        }
    }

    private static boolean forgetting = false;

    /**
     * Keep our fragment out of what Android saves of the activity. When it closes the app for its memory while the picker is
     * open, it makes the activity again from that, looks for the fragment's class in the APK, where there is no Java, and the
     * app crashes (T03-125). Without it the app comes back on its first page.
     */
    private static void forgetFragments(Activity activity) {
        if (forgetting) {
            return;
        }
        activity.getApplication().registerActivityLifecycleCallbacks(new Application.ActivityLifecycleCallbacks() {
            @Override
            public void onActivitySaveInstanceState(Activity saved, Bundle state) {
                // The activity has put its fragments in before it calls this; the name is the platform's.
                state.remove("android:fragments");
            }

            @Override
            public void onActivityCreated(Activity a, Bundle state) {
            }

            @Override
            public void onActivityStarted(Activity a) {
            }

            @Override
            public void onActivityResumed(Activity a) {
            }

            @Override
            public void onActivityPaused(Activity a) {
            }

            @Override
            public void onActivityStopped(Activity a) {
            }

            @Override
            public void onActivityDestroyed(Activity a) {
            }
        });
        forgetting = true;
    }

    /**
     * An invisible fragment: it starts the picker and receives its result, which NativeActivity cannot. When the system closed
     * the app while the picker was open, the answer is lost and the folder has to be picked again (see forgetFragments).
     */
    public static final class PickFragment extends Fragment {
        @Override
        public void onCreate(Bundle state) {
            super.onCreate(state);
            try {
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
                        | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                        | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION);
                if (android.os.Build.VERSION.SDK_INT < 29) {
                    // Android 8 and 9 begin with an empty page "Recent" and hide the phone's storage behind a menu: show it,
                    // and begin there.
                    intent.putExtra("android.content.extra.SHOW_ADVANCED", true);
                    intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, DocumentsContract.buildDocumentUri(
                            "com.android.externalstorage.documents", "primary:"));
                }
                startActivityForResult(intent, REQUEST_TREE);
            } catch (Throwable t) {
                Log.w(TAG, "the folder picker did not open", t);
                setPick("error\t" + describe(t));
                finish();
            }
        }

        @Override
        public void onActivityResult(int requestCode, int resultCode, Intent data) {
            if (requestCode != REQUEST_TREE) {
                return;
            }
            try {
                Uri uri = data == null ? null : data.getData();
                if (resultCode == Activity.RESULT_OK && uri != null) {
                    try {
                        // Keep the grant across restarts, for "Import again".
                        getActivity().getContentResolver().takePersistableUriPermission(
                                uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    } catch (Throwable t) {
                        Log.w(TAG, "the folder grant could not be kept", t);
                    }
                    setPick("picked\t" + uri.toString());
                } else {
                    setPick("cancelled");
                }
            } catch (Throwable t) {
                setPick("error\t" + describe(t));
            }
            finish();
        }

        private void finish() {
            turnBack(getActivity());
            try {
                getFragmentManager().beginTransaction().remove(this).commitAllowingStateLoss();
            } catch (Throwable ignored) {
                // The fragment may already be gone with its activity.
            }
        }
    }

    /** The newest folder grant the app still holds, or null. */
    public static String persistedTree(Context context) {
        try {
            List<UriPermission> grants = context.getContentResolver().getPersistedUriPermissions();
            UriPermission best = null;
            for (UriPermission grant : grants) {
                if (grant.isReadPermission() && DocumentsContract.isTreeUri(grant.getUri())
                        && (best == null || grant.getPersistedTime() > best.getPersistedTime())) {
                    best = grant;
                }
            }
            return best == null ? null : best.getUri().toString();
        } catch (Throwable t) {
            Log.w(TAG, "the folder grants could not be read", t);
            return null;
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // The document tree

    private static String describe(Throwable t) {
        String message = t.getMessage();
        String text = t.getClass().getSimpleName() + (message == null ? "" : ": " + message);
        return text.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
    }

    private static String escape(String text) {
        StringBuilder out = new StringBuilder(text.length() + 8);
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '\\':
                    out.append("\\\\");
                    break;
                case '\t':
                    out.append("\\t");
                    break;
                case '\n':
                    out.append("\\n");
                    break;
                case '\r':
                    out.append("\\r");
                    break;
                default:
                    out.append(c);
            }
        }
        return out.toString();
    }

    private static String stringOf(Cursor cursor, int column) {
        return cursor.isNull(column) ? "" : cursor.getString(column);
    }

    /** "ok\t<root document id>\t<its name>" or "err\t<message>". */
    public static String rootInfo(Context context, String tree) {
        try {
            Uri treeUri = Uri.parse(tree);
            String rootId = DocumentsContract.getTreeDocumentId(treeUri);
            String name = rootId;
            int colon = name.lastIndexOf(':');
            if (colon >= 0 && colon + 1 < name.length()) {
                name = name.substring(colon + 1);
            }
            int slash = name.lastIndexOf('/');
            if (slash >= 0 && slash + 1 < name.length()) {
                name = name.substring(slash + 1);
            }
            Uri docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootId);
            Cursor cursor = context.getContentResolver().query(
                    docUri, new String[] {DocumentsContract.Document.COLUMN_DISPLAY_NAME}, null, null, null);
            if (cursor != null) {
                try {
                    if (cursor.moveToFirst() && !cursor.isNull(0) && cursor.getString(0).length() > 0) {
                        name = cursor.getString(0);
                    }
                } finally {
                    cursor.close();
                }
            }
            return "ok\t" + escape(rootId) + "\t" + escape(name);
        } catch (Throwable t) {
            Log.w(TAG, "the folder could not be read", t);
            return "err\t" + describe(t);
        }
    }

    /**
     * The children of a folder of the tree: "ok\n" and one line per child, "id\tname\tdir(1/0)\tsize(-1 unknown)", with
     * backslash, tab, new line and return escaped as \\ \t \n \r; or "err\n<message>". A line without an id and a name says
     * that the folder has something that is not in the list: a row that could not be read, or a provider that is still loading or
     * met an error on the way (T03-154).
     */
    public static String list(Context context, String tree, String parentId) {
        Cursor cursor = null;
        try {
            Uri treeUri = Uri.parse(tree);
            Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentId);
            cursor = context.getContentResolver().query(children, new String[] {
                    DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                    DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                    DocumentsContract.Document.COLUMN_MIME_TYPE,
                    DocumentsContract.Document.COLUMN_SIZE}, null, null, null);
            if (cursor == null) {
                return "err\nthe folder could not be listed (no answer from its provider)";
            }
            StringBuilder out = new StringBuilder("ok\n");
            Bundle extras = cursor.getExtras();
            boolean gaps = extras != null && (extras.getBoolean(DocumentsContract.EXTRA_LOADING, false)
                    || extras.getString(DocumentsContract.EXTRA_ERROR) != null);
            while (cursor.moveToNext()) {
                String id = stringOf(cursor, 0);
                String name = stringOf(cursor, 1);
                boolean dir = DocumentsContract.Document.MIME_TYPE_DIR.equals(stringOf(cursor, 2));
                long size = cursor.isNull(3) ? -1 : cursor.getLong(3);
                if (id.length() == 0 || name.length() == 0) {
                    gaps = true;
                    continue;
                }
                out.append(escape(id)).append('\t').append(escape(name)).append('\t')
                        .append(dir ? '1' : '0').append('\t').append(dir ? -1 : size).append('\n');
            }
            if (gaps) {
                out.append("\t\t0\t-1\n");
            }
            return out.toString();
        } catch (Throwable t) {
            Log.w(TAG, "a folder could not be listed", t);
            return "err\n" + describe(t);
        } finally {
            if (cursor != null) {
                try {
                    cursor.close();
                } catch (Throwable ignored) {
                    // Nothing to do.
                }
            }
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // Reading files

    /** Open a document of the tree for reading: a handle (1 or more), or -1 (see lastError). */
    public static long open(Context context, String tree, String documentId) {
        try {
            Uri docUri = DocumentsContract.buildDocumentUriUsingTree(Uri.parse(tree), documentId);
            InputStream stream = context.getContentResolver().openInputStream(docUri);
            if (stream == null) {
                throw new java.io.IOException("the provider gave no stream");
            }
            synchronized (LOCK) {
                long handle = nextHandle++;
                OPEN.put(handle, stream);
                return handle;
            }
        } catch (Throwable t) {
            Log.w(TAG, "a file could not be opened", t);
            synchronized (LOCK) {
                lastError = describe(t);
            }
            return -1;
        }
    }

    /** Read at most max bytes into buf from its start: the count (1 or more), -1 at the end, -2 on an error (see lastError). */
    public static int read(long handle, byte[] buf, int max) {
        InputStream stream;
        synchronized (LOCK) {
            stream = OPEN.get(handle);
        }
        if (stream == null) {
            synchronized (LOCK) {
                lastError = "the file is not open";
            }
            return -2;
        }
        try {
            int want = Math.min(max, buf.length);
            if (want <= 0) {
                return -2;
            }
            while (true) {
                int n = stream.read(buf, 0, want);
                if (n != 0) {
                    return n;
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "a file could not be read", t);
            synchronized (LOCK) {
                lastError = describe(t);
            }
            return -2;
        }
    }

    /**
     * Jump over at most count bytes of an open document: how many it jumped over, 0 when the stream cannot jump (one that
     * comes through a pipe) or when it failed; the caller then reads instead.
     */
    public static long skip(long handle, long count) {
        InputStream stream;
        synchronized (LOCK) {
            stream = OPEN.get(handle);
        }
        if (stream == null || count <= 0) {
            return 0;
        }
        try {
            return Math.max(0, stream.skip(count));
        } catch (Throwable t) {
            Log.i(TAG, "a file cannot be jumped in, it is read instead: " + describe(t));
            return 0;
        }
    }

    /** Close a handle from open. */
    public static void close(long handle) {
        InputStream stream;
        synchronized (LOCK) {
            stream = OPEN.remove(handle);
        }
        if (stream != null) {
            try {
                stream.close();
            } catch (Throwable ignored) {
                // Nothing to do.
            }
        }
    }

    /** What went wrong in the last failed open or read. */
    public static String lastError() {
        synchronized (LOCK) {
            return lastError;
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // All files access (T03-080)

    /**
     * Whether this Android has a permission that lets the app read the folders of the main storage by their path. Android 10 has
     * none for an app that does not ask for the old storage in its manifest (T03-165): the read permission is granted there and
     * opens only pictures, music and films. An answer that cannot be had counts as "yes".
     */
    public static boolean hasAllFilesPermission() {
        try {
            return android.os.Build.VERSION.SDK_INT != 29 || android.os.Environment.isExternalStorageLegacy();
        } catch (Throwable t) {
            Log.w(TAG, "the kind of storage could not be read", t);
            return true;
        }
    }

    /**
     * Whether the app may read the folders of the main storage: Environment.isExternalStorageManager() on Android 11 and newer,
     * the read permission before that. Never throws; an answer that cannot be had counts as "no".
     */
    public static boolean hasAllFilesAccess(Context context) {
        try {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                return android.os.Environment.isExternalStorageManager();
            }
            return context.checkSelfPermission(android.Manifest.permission.READ_EXTERNAL_STORAGE)
                    == android.content.pm.PackageManager.PERMISSION_GRANTED;
        } catch (Throwable t) {
            Log.w(TAG, "the storage permission could not be read", t);
            return false;
        }
    }

    /**
     * Open the system page where the player allows this app to read all files (Android 11 and newer: the app's own page, else the
     * list of apps), or ask for the read permission (older). Returns "" when something was shown, else why not.
     */
    public static String requestAllFilesAccess(final Activity activity) {
        try {
            activity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    try {
                        if (android.os.Build.VERSION.SDK_INT >= 30) {
                            try {
                                Intent own = new Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                        Uri.parse("package:" + activity.getPackageName()));
                                activity.startActivity(own);
                            } catch (Throwable first) {
                                Log.w(TAG, "the app's all-files page did not open, trying the list", first);
                                activity.startActivity(new Intent(android.provider.Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                            }
                        } else {
                            askForTheReadPermission(activity);
                        }
                    } catch (Throwable t) {
                        Log.w(TAG, "the storage permission page could not be shown", t);
                    }
                }
            });
            return "";
        } catch (Throwable t) {
            Log.w(TAG, "the storage permission page could not be shown", t);
            return describe(t);
        }
    }

    /**
     * Android 6 to 10: ask for the read permission, or, when the player has chosen "Don't ask again" (the system then shows nothing and
     * answers "no" at once), open the app's own page in the system's settings and say what to switch on there (T03-143). Called on the
     * UI thread. Every request is remembered. After one, shouldShowRequestPermissionRationale is true while the player has only denied
     * (the dialog comes again) and false once they chose "Don't ask again" (the dialog would not come): then the settings page opens.
     * The first ever request always shows the dialog.
     */
    private static void askForTheReadPermission(Activity activity) {
        String permission = android.Manifest.permission.READ_EXTERNAL_STORAGE;
        android.content.SharedPreferences prefs = activity.getSharedPreferences("ss2rs-import", Context.MODE_PRIVATE);
        boolean askedBefore = prefs.getBoolean(ASKED_READ, false);
        if (askedBefore && !activity.shouldShowRequestPermissionRationale(permission)) {
            try {
                activity.startActivity(new Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.parse("package:" + activity.getPackageName())));
                android.widget.Toast.makeText(activity, "Open Permissions and allow Storage, then come back.",
                        android.widget.Toast.LENGTH_LONG).show();
            } catch (Throwable t) {
                Log.w(TAG, "the app's settings page did not open", t);
                android.widget.Toast.makeText(activity,
                        "Open Settings, Apps, this app, Permissions, and allow Storage.",
                        android.widget.Toast.LENGTH_LONG).show();
            }
            return;
        }
        prefs.edit().putBoolean(ASKED_READ, true).apply();
        activity.requestPermissions(new String[] {permission}, 0x55A3);
    }

    /** Free bytes where path is (or where its nearest existing parent is), or -1 when unknown. */
    public static long freeSpace(String path) {
        try {
            File dir = new File(path);
            while (dir != null && !dir.exists()) {
                dir = dir.getParentFile();
            }
            if (dir == null) {
                return -1;
            }
            return new StatFs(dir.getAbsolutePath()).getAvailableBytes();
        } catch (Throwable t) {
            Log.w(TAG, "the free space could not be read", t);
            return -1;
        }
    }
}
