package local.harness.phone;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Looks at the board while the app is closed, as often as Android lets a job without a push service run: every
 * 15 minutes at best, and less often while the phone sleeps.
 */
public final class Watch extends JobService {
    private static final int ID = 1;
    private static final String CHANNEL = "waiting";
    private static final long EVERY_MS = 15 * 60 * 1000;

    static void start(Context context) {
        JobScheduler jobs = context.getSystemService(JobScheduler.class);
        if (jobs.getPendingJob(ID) != null) return;
        jobs.schedule(new JobInfo.Builder(ID, new ComponentName(context, Watch.class))
                .setPeriodic(EVERY_MS)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true)
                .build());
    }

    static void stop(Context context) {
        context.getSystemService(JobScheduler.class).cancel(ID);
        quiet(context);
    }

    static void quiet(Context context) {
        context.getSystemService(NotificationManager.class).cancel(ID);
    }

    @Override
    public boolean onStartJob(JobParameters job) {
        new Thread(() -> {
            try {
                look();
            } catch (Link.Problem | JSONException error) {
                // The computer is off or elsewhere. That is no news; the app says it when it is opened.
            }
            jobFinished(job, false);
        }).start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters job) {
        return false;
    }

    private void look() throws Link.Problem, JSONException {
        // Android may run the job the moment it is scheduled, which is in pairing, before the page has read the board.
        if (MainActivity.shown) return;
        Kept kept = new Kept(this);
        Link.Computer computer = kept.computer();
        if (computer == null) return;
        JSONObject reading = new JSONObject(Link.ask(computer, "board", new JSONObject()));
        int fresh = kept.newOn(reading);
        JSONObject board = reading.optJSONObject("board");
        if (board == null) return;
        JSONArray requests = board.getJSONArray("requests");
        if (requests.length() == 0) quiet(this);
        else if (fresh > 0) tell(requests.length(), requests.getJSONObject(requests.length() - 1).getString("what"));
    }

    private void tell(int waiting, String newest) {
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return;
        NotificationManager notifications = getSystemService(NotificationManager.class);
        notifications.createNotificationChannel(
                new NotificationChannel(CHANNEL, getString(R.string.channel), NotificationManager.IMPORTANCE_DEFAULT));
        String title = getResources().getQuantityString(R.plurals.waiting, waiting, waiting);
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        // A lock screen that hides what is private shows the count alone. There is no button here to approve with.
        Notification count = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.sign).setContentTitle(title).build();
        notifications.notify(ID, new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.sign).setContentTitle(title).setContentText(newest)
                .setStyle(new Notification.BigTextStyle().bigText(newest))
                .setContentIntent(open).setAutoCancel(true)
                .setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(count).build());
    }
}
