package local.harness.phone;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.Test;

public class LinkTest {
    /** The same values are in the tests of {@code apps/desktop/src/phone.rs}. */
    @Test
    public void bothSidesComputeTheSameProof() {
        assertEquals("fa26c5597e528c9062c164201a89f99908ce91b04db424cb253ff6b54a86d595",
                Link.prove("GOODGOODGOODGOOD", "phone", "aa", "bb", "cc"));
    }

    @Test
    public void noCodeMatchesNothing() {
        assertEquals("", Link.prove("", "computer", "aa", "bb", "cc"));
        assertFalse(Link.same("", ""));
        assertTrue(Link.same("ab", "ab"));
        assertFalse(Link.same("ab", "ac"));
    }

    @Test
    public void anAddressAndACodeAreReadAsTyped() throws Exception {
        assertEquals("ABCD2345", Link.code(" abcd-23 45\n"));
        assertEquals(new Link.Address("192.168.1.20", 47600), Link.address(" 192.168.1.20 "));
        assertEquals(new Link.Address("desk.example", 5000), Link.address("desk.example:5000"));
        for (String wrong : new String[] {"", ":1", "a:b", "a:0", "a:70000", "a:1:2"}) {
            assertEquals(wrong, "away", assertThrows(Link.Problem.class, () -> Link.address(wrong)).kind);
        }
    }

    @Test
    public void onlyAPairingCodeIsScanned() throws Exception {
        JSONObject read = Link.scanned("harness-phone:192.168.1.20:47600/ABCD");
        assertEquals("192.168.1.20:47600", read.getString("address"));
        assertEquals("ABCD", read.getString("code"));
        for (String wrong : new String[] {"https://example.com/x", "harness-phone:", "harness-phone:a", "harness-phone:/x", "harness-phone:a/b/c"}) {
            assertThrows(wrong, Link.Problem.class, () -> Link.scanned(wrong));
        }
    }
}
