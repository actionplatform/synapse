"use client";

import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";

import { api, token, Unauthorized, type Job, type Node } from "@/lib/api";

interface Cluster {
  ready: boolean;
  loaded: boolean;
  session: string;
  nodes: Node[];
  jobs: Job[];
  error: string;
  denied: string;
  refresh: () => Promise<void>;
  login: (value: string) => void;
  logout: () => void;
}

const Context = createContext<Cluster | null>(null);

export function ClusterProvider({ children }: { children: ReactNode }) {
  const [ready, setReady] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [session, setSession] = useState("");
  const [nodes, setNodes] = useState<Node[]>([]);
  const [jobs, setJobs] = useState<Job[]>([]);
  const [error, setError] = useState("");
  const [denied, setDenied] = useState("");

  const logout = useCallback(() => {
    token.clear();
    setSession("");
    setNodes([]);
    setJobs([]);
    setLoaded(false);
  }, []);

  const login = useCallback((value: string) => {
    token.set(value);
    setDenied("");
    setSession(value);
  }, []);

  const refresh = useCallback(async () => {
    const current = token.get();

    try {
      const [nextNodes, nextJobs] = await Promise.all([api.nodes(), api.jobs()]);

      if (token.get() !== current) {
        return;
      }

      setNodes(nextNodes);
      setJobs(nextJobs);
      setLoaded(true);
      setError("");
    } catch (failure) {
      if (token.get() !== current) {
        return;
      }

      if (failure instanceof Unauthorized) {
        setDenied(failure.message);
        logout();
        return;
      }

      setError("server unreachable");
    }
  }, [logout]);

  useEffect(() => {
    setSession(token.get());
    setReady(true);
  }, []);

  useEffect(() => {
    if (!session) {
      return;
    }

    refresh();

    const timer = setInterval(refresh, 1000);

    return () => clearInterval(timer);
  }, [session, refresh]);

  return (
    <Context.Provider value={{ ready, loaded, session, nodes, jobs, error, denied, refresh, login, logout }}>{children}</Context.Provider>
  );
}

export function useCluster() {
  const cluster = useContext(Context);

  if (!cluster) {
    throw new Error("useCluster requires ClusterProvider");
  }

  return cluster;
}
