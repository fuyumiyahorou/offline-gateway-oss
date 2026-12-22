package org.example.localstategateway;

import android.app.*;
import android.content.*;
import android.os.IBinder;
import java.io.*;

public final class Host extends Service {
    static volatile String state = "Idle";
    static volatile boolean active;
    private volatile Process child;
    private volatile boolean stopping;

    static Process launch(Context context, File dir, String... args) throws IOException {
        String[] command = new String[args.length + 1];
        command[0] = context.getApplicationInfo().nativeLibraryDir + "/libgateway.so";
        System.arraycopy(args, 0, command, 1, args.length);
        ProcessBuilder builder = new ProcessBuilder(command).directory(dir).redirectErrorStream(true);
        String cache = context.getCacheDir().getAbsolutePath();
        builder.environment().put("TMPDIR", cache);
        builder.environment().put("SQLITE_TMPDIR", cache);
        Process process = builder.start();
        // Drain diagnostics without depending on a device path or retaining user data.
        new Thread(() -> {
            try (InputStream stream = process.getInputStream()) {
                byte[] buffer = new byte[8192];
                while (stream.read(buffer) != -1) { /* drain */ }
            } catch (IOException ignored) { /* process exited */ }
        }).start();
        return process;
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (active) return START_NOT_STICKY;
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel("local", "Gateway",
            NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, Main.class),
            PendingIntent.FLAG_IMMUTABLE);
        startForeground(1, new Notification.Builder(this, "local")
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentTitle("Local State Gateway").setContentText("Tap to manage")
            .setContentIntent(open).build());
        // Activity callbacks and service start run on the main thread. A
        // pending start must not race an import or asset verification.
        if (Main.working.get()) {
            stopSelf(id);
            return START_NOT_STICKY;
        }
        active = true;
        state = "Starting";
        new Thread(() -> {
            try {
                File profile = new File(getFilesDir(), "profile");
                child = launch(this, profile, new File(profile, "config.toml").getAbsolutePath());
                if (stopping) signalStop();
                else state = "Gateway process running";
                int code = child.waitFor();
                state = code == 0 ? "Stopped" : "Gateway exited (" + code + "). Check profile and ports.";
            } catch (Exception e) {
                state = "Launch failed";
            } finally {
                child = null;
                active = false;
                stopSelf();
            }
        }).start();
        return START_NOT_STICKY;
    }

    private void signalStop() {
        Process p = child;
        if (p == null) return;
        try { p.getOutputStream().close(); }
        catch (IOException ignored) { p.destroy(); }
    }

    @Override public void onDestroy() {
        stopping = true;
        signalStop();
        super.onDestroy();
    }
}
