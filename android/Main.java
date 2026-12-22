package org.example.localstategateway;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.widget.*;
import java.io.*;
import java.nio.file.Files;
import java.util.UUID;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.*;

public final class Main extends Activity {
    static final AtomicBoolean working = new AtomicBoolean();
    private TextView status;
    private File profile;

    private void button(LinearLayout panel, String label, Runnable task) {
        Button button = new Button(this);
        button.setText(label);
        button.setOnClickListener(v -> { if (!working.get()) task.run(); });
        panel.addView(button);
    }

    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        getExternalFilesDir(null); // Create the app-owned USB exchange directory.
        profile = new File(getFilesDir(), "profile");
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setPadding(32, 32, 32, 32);
        status = new TextView(this);
        status.setTextSize(18);
        panel.addView(status);
        button(panel, "Test native gateway", () -> runTask(null));
        button(panel, "Import trusted profile ZIP", () -> {
            if (profile.exists()) { Host.state = "Profile already installed. No changes made."; return; }
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE).setType("application/zip"), 1);
        });
        button(panel, "Start", () -> {
            if (!profile.isDirectory()) Host.state = "Import a mobile profile first";
            else if (!Host.active) startForegroundService(new Intent(this, Host.class));
        });
        button(panel, "Stop", () -> stopService(new Intent(this, Host.class)));
        ScrollView scroll = new ScrollView(this);
        scroll.addView(panel);
        setContentView(scroll);
    }

    private final Runnable refresh = new Runnable() {
        public void run() {
            String text = "Local State Gateway\n" + Host.state;
            if (!text.contentEquals(status.getText())) status.setText(text);
            status.postDelayed(this, 400);
        }
    };
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
    }
    @Override protected void onResume() {
        super.onResume(); refresh.run();
        String ticket = getIntent().getStringExtra("assetSync");
        getIntent().removeExtra("assetSync");
        if (ticket == null || !ticket.matches("[0-9a-f]{32}") || Host.active
                || !working.compareAndSet(false, true)) return;
        boolean apply = getIntent().getBooleanExtra("apply", false);
        Host.state = "Verifying assets and state";
        new Thread(() -> {
            try {
                new AssetSync(this, profile, "state", ticket).run(apply);
                Host.state = apply ? "Assets verified. State unchanged." : "Waiting for backup verification";
            } catch (Exception error) {
                Host.state = "Asset sync failed. Check the desktop log.";
            } finally {
                working.set(false);
            }
        }).start();
    }
    @Override protected void onPause() { status.removeCallbacks(refresh); super.onPause(); }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == 1 && result == RESULT_OK && data != null && data.getData() != null)
            runTask(data.getData());
    }

    private void runTask(Uri uri) {
        if (Host.active || !working.compareAndSet(false, true)) return;
        Host.state = "Checking...";
        new Thread(() -> {
            File stage = null;
            String step = "preparing storage";
            try {
                stage = Files.createTempDirectory(profile.getParentFile().toPath(), "incoming-").toFile();
                if (uri == null) {
                    check(stage, "--init-synthetic", new File(stage, "sample").getAbsolutePath());
                    if (!new File(stage, "sample/config.toml").isFile()) throw new IOException();
                    Host.state = "Native test passed";
                } else {
                    if (profile.exists()) throw new IOException();
                    step = "reading ZIP";
                    unpack(uri, stage);
                    step = "checking TLS settings";
                    if (!new File(stage, "private-tls.json").isFile()) throw new IOException();
                    Files.write(new File(stage, "admin.key").toPath(),
                        (UUID.randomUUID().toString() + UUID.randomUUID()).getBytes("UTF-8"));
                    step = "validating profile";
                    check(stage, new File(stage, "config.toml").getAbsolutePath(), "--check");
                    step = "installing profile";
                    Files.move(stage.toPath(), profile.toPath());
                    Host.state = "Profile ready";
                }
            } catch (Exception e) {
                Host.state = uri == null ? "Native test failed" : "Failed " + step + " (" + e.getClass().getSimpleName() + ")";
            } finally {
                if (stage != null) discard(stage);
                working.set(false);
            }
        }).start();
    }

    private void check(File dir, String... args) throws Exception {
        Process p = Host.launch(this, dir, args);
        try {
            if (!p.waitFor(180, TimeUnit.SECONDS)) throw new java.util.concurrent.TimeoutException();
            if (p.exitValue() != 0) throw new IllegalStateException();
        } finally { if (p.isAlive()) p.destroyForcibly(); }
    }

    private void unpack(Uri uri, File dir) throws IOException {
        long remaining = 8L << 30;
        int count = 0;
        byte[] buffer = new byte[65536];
        try (ZipInputStream zip = new ZipInputStream(getContentResolver().openInputStream(uri))) {
            for (ZipEntry item; (item = zip.getNextEntry()) != null;) {
                String name = item.getName();
                if (++count > 65536 || name.startsWith("/") || name.contains("\\")
                    || name.contains("..") || name.split("/").length > 32
                    || name.equals("admin.key")) throw new IOException();
                File dest = new File(dir, name);
                if (!dest.getCanonicalPath().startsWith(dir.getCanonicalPath() + "/"))
                    throw new IOException();
                if (item.isDirectory()) { Files.createDirectories(dest.toPath()); continue; }
                Files.createDirectories(dest.getParentFile().toPath());
                if (!dest.createNewFile()) throw new IOException();
                try (OutputStream out = new FileOutputStream(dest)) {
                    for (int n; (n = zip.read(buffer)) != -1;) {
                        if ((remaining -= n) < 0) throw new IOException();
                        out.write(buffer, 0, n);
                    }
                }
            }
        }
    }

    private static void discard(File file) {
        File[] children = file.listFiles();
        if (children != null) for (File child : children) discard(child);
        file.delete();
    }
}
