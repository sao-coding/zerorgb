import { useEffect, useState } from "react";
import { fetchSensors, fetchSensorStatus } from "@/lib/api";
import type { SensorSourceStatus, SystemSensorInfo } from "@/types/api";

/** System sensors from the sensor hub (loaded once per mount; empty while loading or on error). */
export function useSensors(enabled = true): SystemSensorInfo[] {
  const [sensors, setSensors] = useState<SystemSensorInfo[]>([]);
  useEffect(() => {
    if (!enabled) return;
    let dead = false;
    fetchSensors()
      .then((s) => {
        if (!dead) setSensors(s);
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [enabled]);
  return sensors;
}

/** Sources that cannot provide readings right now (empty while loading or when all work). */
export function useSensorProblems(enabled = true): SensorSourceStatus[] {
  const [problems, setProblems] = useState<SensorSourceStatus[]>([]);
  useEffect(() => {
    if (!enabled) return;
    let dead = false;
    fetchSensorStatus()
      .then((s) => {
        if (!dead) setProblems(s.filter((x) => x.status.state !== "ok"));
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [enabled]);
  return problems;
}
