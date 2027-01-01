package io.github.ihorihorevych.ss2rs;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.AlertDialog;
import android.app.ApplicationExitInfo;
import android.content.ClipData;
import android.content.ContentValues;
import android.content.Context;
import android.content.DialogInterface;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.provider.MediaStore;
import android.util.Log;
import android.widget.Toast;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.List;
import java.util.Locale;

/**
 * What a player is told when the game failed, and the report they can send (roadmap T03-122, docs/ANDROID.md).
 *
 * Called from crates/ss2-android/src/report.rs; the words and the report are made in crates/ss2-app/src/report.rs. Loaded
 * like Importer, and by the same rules: static methods that catch every Throwable and never throw.
 */
public final class Reports {
    private static final String TAG = "SS2RS";
    /** The folder of the reports, inside the phone's Download folder. */
    private static final String FOLDER = "Download/SS2RS";
    /** No more of the system's record of a crash than this is read. */
    private static final int TRACE_MOST = 512 * 1024;

    private static volatile boolean open = false;

    private Reports() {
    }

    /** The phone and its Android, for the head of the report. */
    public static String phone() {
        try {
            String text = Build.MANUFACTURER + " " + Build.MODEL + " (" + Build.HARDWARE + "), Android "
                    + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + "), ";
            return text + (Build.SUPPORTED_ABIS.length > 0 ? Build.SUPPORTED_ABIS[0] : "?");
        } catch (Throwable t) {
            Log.w(TAG, "the phone's name could not be read", t);
            return "unknown";
        }
    }

    /**
     * How the app's last process ended: reason, importance, time in milliseconds and the system's words, separated by tabs;
     * "" when the system has no record (Android 10 and older have none).
     */
    public static String lastEnd(Context context) {
        try {
            if (Build.VERSION.SDK_INT < 30) {
                return "";
            }
            ApplicationExitInfo last = last(context);
            if (last == null) {
                return "";
            }
            String words = last.getDescription();
            return last.getReason() + "\t" + last.getImportance() + "\t" + last.getTimestamp() + "\t"
                    + (words == null ? "" : words) + " (status " + last.getStatus() + ")";
        } catch (Throwable t) {
            Log.w(TAG, "the end of the last run could not be read", t);
            return "";
        }
    }

    /** The system's record of that end (a text for "isn't responding", a binary one for a crash), empty when there is none. */
    public static byte[] lastTrace(Context context) {
        try {
            if (Build.VERSION.SDK_INT < 30) {
                return new byte[0];
            }
            ApplicationExitInfo last = last(context);
            InputStream trace = last == null ? null : last.getTraceInputStream();
            if (trace == null) {
                return new byte[0];
            }
            try {
                ByteArrayOutputStream all = new ByteArrayOutputStream();
                byte[] piece = new byte[16 * 1024];
                int got;
                while (all.size() < TRACE_MOST && (got = trace.read(piece)) > 0) {
                    all.write(piece, 0, got);
                }
                return all.toByteArray();
            } finally {
                trace.close();
            }
        } catch (Throwable t) {
            Log.w(TAG, "the record of the last crash could not be read", t);
            return new byte[0];
        }
    }

    private static ApplicationExitInfo last(Context context) {
        ActivityManager manager = (ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE);
        List<ApplicationExitInfo> ends = manager.getHistoricalProcessExitReasons(null, 0, 1);
        return ends.isEmpty() ? null : ends.get(0);
    }

    /**
     * Ask the player with the phone's own dialog. words has its words in the player's language, a line each: the button that
     * closes it, the one that sends, the one that opens the group, the heading of the list of apps, and the starts of "saved
     * as" and "could not be sent". The button that sends saves report as a file and lets the player pick the app that
     * gets it; brief is what goes out as a message where no file can be handed over. With an address in group a button more opens
     * it. Does not wait: see showing.
     */
    public static void show(final Activity activity, final String message, final String words, final String report,
            final String brief, final String group) {
        open = true;
        try {
            activity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    try {
                        ask(activity, message, words.split("\n"), report, brief, group);
                    } catch (Throwable t) {
                        Log.w(TAG, "the message could not be shown", t);
                        open = false;
                    }
                }
            });
        } catch (Throwable t) {
            Log.w(TAG, "the message could not be shown", t);
            open = false;
        }
    }

    /** Whether the dialog of show is still there. */
    public static boolean showing() {
        return open;
    }

    private static void ask(final Activity activity, String message, final String[] words, final String report,
            final String brief, final String group) {
        if (activity.isFinishing() || activity.isDestroyed()) {
            open = false;
            return;
        }
        AlertDialog.Builder builder = new AlertDialog.Builder(activity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("SS2RS")
                .setMessage(message)
                .setPositiveButton(words[1], new DialogInterface.OnClickListener() {
                    @Override
                    public void onClick(DialogInterface dialog, int which) {
                        send(activity, words, report, brief);
                    }
                })
                .setNegativeButton(words[0], null)
                .setOnDismissListener(new DialogInterface.OnDismissListener() {
                    @Override
                    public void onDismiss(DialogInterface dialog) {
                        open = false;
                    }
                });
        if (!group.isEmpty()) {
            builder.setNeutralButton(words[2], new DialogInterface.OnClickListener() {
                @Override
                public void onClick(DialogInterface dialog, int which) {
                    try {
                        activity.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(group)));
                    } catch (Throwable t) {
                        Log.w(TAG, "the group could not be opened", t);
                        Toast.makeText(activity, group, Toast.LENGTH_LONG).show();
                    }
                }
            });
        }
        AlertDialog dialog = builder.create();
        // A thumb that was already on its way to the game does not answer.
        dialog.setCanceledOnTouchOutside(false);
        dialog.show();
    }

    private static void send(Activity activity, String[] words, String report, String brief) {
        try {
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType("text/plain");
            send.putExtra(Intent.EXTRA_SUBJECT, "SS2RS report");
            String name = "ss2rs-report-" + new SimpleDateFormat("yyyyMMdd-HHmmss", Locale.ROOT).format(new Date()) + ".txt";
            Uri file = save(activity, name, report);
            if (file != null) {
                send.putExtra(Intent.EXTRA_STREAM, file);
                // The grant follows the clip through the system's list of apps.
                send.setClipData(ClipData.newRawUri(name, file));
                send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                Toast.makeText(activity, words[4] + " " + FOLDER + "/" + name, Toast.LENGTH_LONG).show();
            } else {
                send.putExtra(Intent.EXTRA_TEXT, brief);
            }
            Intent chooser = Intent.createChooser(send, words[3]);
            chooser.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            activity.startActivity(chooser);
        } catch (Throwable t) {
            Log.w(TAG, "the report could not be sent", t);
            Toast.makeText(activity, words[5] + " " + t, Toast.LENGTH_LONG).show();
        }
    }

    /** Save a report in the phone's Download folder, which needs no permission since Android 10; null when it cannot be. */
    private static Uri save(Context context, String name, String report) {
        if (Build.VERSION.SDK_INT < 29) {
            return null;
        }
        Uri file = null;
        try {
            ContentValues values = new ContentValues();
            values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
            values.put(MediaStore.MediaColumns.MIME_TYPE, "text/plain");
            values.put(MediaStore.MediaColumns.RELATIVE_PATH, FOLDER);
            file = context.getContentResolver().insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values);
            if (file == null) {
                return null;
            }
            try (OutputStream out = context.getContentResolver().openOutputStream(file)) {
                out.write(report.getBytes(StandardCharsets.UTF_8));
            }
            return file;
        } catch (Throwable t) {
            Log.w(TAG, "the report could not be saved", t);
            if (file != null) {
                try {
                    context.getContentResolver().delete(file, null, null);
                } catch (Throwable ignored) {
                    // An empty file stays behind.
                }
            }
            return null;
        }
    }
}
