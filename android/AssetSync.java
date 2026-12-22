package org.example.localstategateway;

import android.content.Context;
import java.io.*;
import java.nio.file.*;
import java.security.MessageDigest;
import java.util.*;

/** Offline, two-step update. Only the APK can specify replacement paths and hashes. */
final class AssetSync {
    private final File live, saves, exchange;
    private final Context app;
    private final String ticket;

    AssetSync(Context app, File live, String state, String ticket) throws IOException {
        this.app = app;
        this.live = live;
        this.ticket = ticket;
        File external = app.getExternalFilesDir(null);
        if (external == null || !ticket.matches("[0-9a-f]{32}")) throw new IOException("Invalid request");
        saves = new File(live, state);
        exchange = new File(external, "sync-" + ticket);
    }

    private static String hash(File file) throws Exception {
        if (!file.exists()) return "-";
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[262144];
        try (InputStream in = new FileInputStream(file)) {
            for (int n; (n = in.read(buffer)) != -1;) digest.update(buffer, 0, n);
        }
        StringBuilder hex = new StringBuilder();
        for (byte b : digest.digest()) hex.append(String.format(Locale.ROOT, "%02x", b & 255));
        return hex.toString();
    }

    private static void write(File dir, String name, String data) throws IOException {
        Path tmp = new File(dir, UUID.randomUUID() + ".part").toPath();
        try {
            Files.write(tmp, data.getBytes("UTF-8"), StandardOpenOption.CREATE_NEW);
            Files.move(tmp, new File(dir, name).toPath(), StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(tmp);
        }
    }

    private static String read(File file) throws IOException {
        return new String(Files.readAllBytes(file.toPath()), "UTF-8").trim();
    }

    private static void copy(File src, File dst, String digest) throws Exception {
        Files.createDirectories(dst.getParentFile().toPath());
        try (InputStream input = new FileInputStream(src);
             OutputStream output = Files.newOutputStream(dst.toPath(), StandardOpenOption.CREATE_NEW)) {
            byte[] buffer = new byte[262144];
            for (int n; (n = input.read(buffer)) != -1;) output.write(buffer, 0, n);
        }
        if (!hash(dst).equals(digest)) throw new IOException("Copy failed");
    }

    private void snapshot(File dir, boolean export, StringBuilder list) throws Exception {
        File[] entries = dir.listFiles();
        if (entries == null) throw new IOException("Missing state directory");
        Arrays.sort(entries);
        for (File file : entries) {
            if (Files.isSymbolicLink(file.toPath())) throw new IOException("Unexpected link");
            if (file.isDirectory()) { snapshot(file, export, list); continue; }
            String name = saves.toPath().relativize(file.toPath()).toString();
            if (!name.matches("[A-Za-z0-9_./-]+")) throw new IOException("Unexpected state name");
            String digest = hash(file);
            if (export) copy(file, new File(exchange, "backup/" + name), digest);
            list.append(digest).append("  ").append(name).append('\n');
        }
    }

    private String snapshot(boolean export) throws Exception {
        StringBuilder list = new StringBuilder();
        snapshot(saves, export, list);
        if (list.length() == 0) throw new IOException("No state to back up");
        return list.toString();
    }

    private static void clean(File dir) throws IOException {
        if (!dir.exists()) return;
        if (dir.isDirectory() && !Files.isSymbolicLink(dir.toPath()))
            for (File child : Objects.requireNonNull(dir.listFiles())) clean(child);
        Files.delete(dir.toPath());
    }

    private Map<String,String> changes() throws Exception {
        Map<String,String> changes = new LinkedHashMap<>();
        Set<String> seen = new HashSet<>();
        try (BufferedReader reader = new BufferedReader(new InputStreamReader(
                app.getAssets().open("asset-sync.tsv"), "UTF-8"))) {
            for (String line; (line = reader.readLine()) != null;) {
                String[] row = line.split("\t");
                if (row.length != 3 || !row[0].matches("-|[0-9a-f]{64}")
                    || !row[1].matches("[0-9a-f]{64}") || !seen.add(row[2])
                    || !row[2].matches("(input/)?assets/([A-Za-z0-9_-]+/)*[A-Za-z0-9_-]+[.](bin|txt|sqlite)"))
                    throw new IOException("Invalid signed asset list");
                File target = new File(live, row[2]);
                if (!target.getCanonicalFile().equals(new File(live.getCanonicalFile(), row[2])))
                    throw new IOException("Unexpected asset path");
                String actual = hash(target);
                if (actual.equals(row[1])) continue;
                if (!actual.equals(row[0])) throw new IOException("Different baseline: " + row[2]);
                changes.put(row[2], row[1]);
            }
        }
        if (seen.isEmpty()) throw new IOException("Empty asset list");
        return changes;
    }

    // Never rename between the exchange, staging and live directories.
    private static void replace(File src, Path dst, String digest) throws Exception {
        Files.createDirectories(dst.getParent());
        Path pending = Files.createTempFile(dst.getParent(), ".incoming-", ".part");
        try {
            Files.copy(src.toPath(), pending, StandardCopyOption.REPLACE_EXISTING);
            if (!hash(pending.toFile()).equals(digest)) throw new IOException("Copy failed");
            Files.move(pending, dst, StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(pending);
        }
    }

    private void update(Map<String,String> changes, String before) throws Exception {
        File stage = Files.createTempDirectory(app.getFilesDir().toPath(), "asset-").toFile();
        List<String> applied = new ArrayList<>();
        boolean removable = true;
        try {
            for (String key : changes.keySet()) {
                File dest = new File(live, key);
                if (!hash(new File(exchange, "delta/" + key)).equals(changes.get(key)))
                    throw new IOException("Invalid delta");
                if (dest.exists()) copy(dest, new File(stage, "old/" + key), hash(dest));
            }
            for (String key : changes.keySet()) {
                Path dst = new File(live, key).toPath();
                replace(new File(exchange, "delta/" + key), dst, changes.get(key));
                applied.add(key);
            }
            if (!changes().isEmpty()) throw new IOException("Asset verification failed");
            String after = snapshot(false);
            if (!before.equals(after)) throw new IOException("State changed");
            write(exchange, "after.txt", after);
        } catch (Exception error) {
            removable = false;
            Collections.reverse(applied);
            for (String key : applied) {
                File old = new File(stage, "old/" + key);
                Path dst = new File(live, key).toPath();
                if (old.exists()) replace(old, dst, hash(old));
                else Files.delete(dst);
            }
            removable = true;
            throw error;
        } finally {
            if (removable) clean(stage);
        }
    }

    void run(boolean apply) throws Exception {
        String action = apply ? "apply" : "check";
        File request = new File(exchange.getParentFile(), "sync-" + ticket + "-" + action + ".request");
        if (!request.isFile()) throw new IOException("Missing local request");
        if (!apply) Files.createDirectory(exchange.toPath());
        try {
            String value = read(request);
            Files.delete(request.toPath());
            if (!live.isDirectory() || new File(exchange.getParentFile(), "runtime.zip").exists())
                throw new IOException("Missing profile or pending import");
            Map<String,String> changes = changes();
            File proof = new File(app.getFilesDir(), "asset-sync.proof");
            if (!apply) {
                if (!ticket.equals(value)) throw new IOException("Invalid ticket");
                String before = snapshot(true);
                write(exchange, "before.txt", before);
                StringBuilder list = new StringBuilder();
                for (String key : changes.keySet()) {
                    Files.createDirectories(new File(exchange, "delta/" + key).getParentFile().toPath());
                    list.append(key).append('\n');
                }
                write(exchange, "pending.txt", list.toString());
                write(proof.getParentFile(), proof.getName(), ticket + ":" + hash(new File(exchange, "before.txt")));
            } else {
                if (!value.matches("[a-f0-9]{64}") || !read(proof).equals(ticket + ":" + value)
                    || !hash(new File(exchange, "before.txt")).equals(value))
                    throw new IOException("Unverified backup");
                String before = snapshot(false);
                if (!before.trim().equals(read(new File(exchange, "before.txt"))))
                    throw new IOException("State changed after backup");
                Files.delete(proof.toPath());
                update(changes, before);
                clean(new File(exchange, "backup"));
                clean(new File(exchange, "delta"));
            }
            write(exchange, action + ".status", "OK");
        } catch (Exception error) {
            if (!apply) clean(new File(exchange, "backup"));
            write(exchange, action + ".status", "ERROR " + error.getClass().getSimpleName() + " " + error.getMessage());
            throw error;
        }
    }
}
