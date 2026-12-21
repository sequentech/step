// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;

/** A stand-in for the viz-ocr service on a free local port, answering every read the same way. */
final class VizOcrStub implements AutoCloseable {
  private final HttpServer server;
  private final List<String> requests = new CopyOnWriteArrayList<>();
  private volatile int status = 200;
  private volatile String body = "{}";
  private volatile long delayMs;

  VizOcrStub() throws IOException {
    server = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
    server.setExecutor(Executors.newCachedThreadPool());
    server.createContext(
        VizOcrClient.READ_PATH,
        exchange -> {
          requests.add(
              new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
          try {
            if (delayMs > 0) Thread.sleep(delayMs);
          } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
          }
          byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
          exchange.getResponseHeaders().add("Content-Type", "application/json");
          try {
            exchange.sendResponseHeaders(status, bytes.length);
            try (OutputStream out = exchange.getResponseBody()) {
              out.write(bytes);
            }
          } catch (IOException ignored) {
            // The client gave up waiting.
          }
        });
    server.start();
  }

  VizOcrStub answer(int status, String body) {
    this.status = status;
    this.body = body;
    return this;
  }

  VizOcrStub delay(long millis) {
    this.delayMs = millis;
    return this;
  }

  String url() {
    return "http://127.0.0.1:" + server.getAddress().getPort();
  }

  VizOcrClient client(long timeoutMs) {
    return new VizOcrClient(true, url(), Duration.ofMillis(timeoutMs));
  }

  List<String> requests() {
    return requests;
  }

  /** A tier A or B answer with a synthetic middle name. */
  static String middleName(String tier, String value, String folded) {
    return """
        {"tier":"%s","reasons":[],
         "fields":{"middle_name":{"value":"%s","folded":"%s","present":true,"confidence":0.97}},
         "calibration":{"surname":{"distance":0},"given_names":{"distance":%d}},
         "image":{"cap_height_px":16,"width":1280,"height":720},
         "timings_ms":{"total":527},
         "pipeline":{"version":"viz-ocr-rs 0.1.0","config_sha256":"synthetic"}}
        """
        .formatted(tier, value, folded, "A".equals(tier) ? 0 : 1);
  }

  /** A tier A answer for a passport that prints no middle name. */
  static String noMiddleName() {
    return """
        {"tier":"A","reasons":[],
         "fields":{"middle_name":{"value":"","folded":"","present":false,"confidence":0.95}},
         "calibration":{"surname":{"distance":0},"given_names":{"distance":0}},
         "timings_ms":{"total":480}}
        """;
  }

  @Override
  public void close() {
    server.stop(0);
  }
}
