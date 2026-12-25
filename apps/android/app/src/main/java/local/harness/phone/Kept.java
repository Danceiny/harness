package local.harness.phone;

import android.content.Context;
import android.content.SharedPreferences;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What the phone remembers, in the app's own storage: the computer, and what the person has been told of. */
final class Kept {
    private final SharedPreferences kept;

    Kept(Context context) {
        kept = context.getSharedPreferences("desk", Context.MODE_PRIVATE);
    }

    /** Null: not paired. */
    Link.Computer computer() {
        String token = kept.getString("token", null);
        if (token == null) return null;
        return new Link.Computer(kept.getString("host", ""), kept.getInt("port", Link.PORT), kept.getString("print", ""), token);
    }

    void pairedWith(Link.Computer computer) {
        kept.edit().clear().putString("host", computer.host()).putInt("port", computer.port())
                .putString("print", computer.print()).putString("token", computer.token()).apply();
    }

    void forget() {
        kept.edit().clear().apply();
    }

    /** The requests on this board, and how many of them the person has not been told of. They are now. */
    int newOn(JSONObject reading) throws JSONException {
        JSONObject board = reading.optJSONObject("board");
        if (board == null) return 0; // Unread is not empty.
        Set<String> now = new HashSet<>();
        JSONArray requests = board.getJSONArray("requests");
        for (int index = 0; index < requests.length(); index++) now.add(requests.getJSONObject(index).getString("digest"));
        Set<String> fresh = new HashSet<>(now);
        fresh.removeAll(kept.getStringSet("told", Set.of()));
        kept.edit().putStringSet("told", now).apply();
        return fresh.size();
    }
}
